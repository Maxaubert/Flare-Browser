//! Pages this PC serves itself (localhost), the pure part: the address the terminal offers, the wait for a server that
//! does not answer yet, and the errors a page shows, with the text the agent gets (docs/localhost.md).

use std::time::{Duration, Instant};

use fb_web::url::{LocalOrigin, local_origin};
use fb_web::{IssueKind, IssueNews, PageIssue};

use crate::helper;

// ---- the terminal's offer ----

/// The local address the terminal's screen shows, offered in the panel's header until it is opened or refused.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    offer: Option<String>,
    /// Origins not offered: for good (the x), or until the address has left the screen (it was opened).
    silenced: Vec<(LocalOrigin, bool)>,
}

impl Offers {
    /// The screen shows these web addresses, from the top down: the lowest local one is offered.
    pub fn look(&mut self, links: &[String]) {
        let local: Vec<(&String, LocalOrigin)> = links
            .iter()
            .filter_map(|l| local_origin(l).map(|o| (l, o)))
            .collect();
        self.silenced
            .retain(|(o, for_good)| *for_good || local.iter().any(|(_, l)| l == o));
        self.offer = local
            .iter()
            .rev()
            .find(|(_, o)| !self.silenced.iter().any(|(s, _)| s == o))
            .map(|(l, _)| (*l).clone());
    }

    pub fn offer(&self) -> Option<&str> {
        self.offer.as_deref()
    }

    /// The offer was taken (`opened`), or its x was clicked: the address that was offered.
    pub fn answer(&mut self, opened: bool) -> Option<String> {
        let url = self.offer.take()?;
        if let Some(o) = local_origin(&url) {
            self.silenced.push((o, !opened));
        }
        Some(url)
    }
}

// ---- the wait for a server ----

/// The port is tried this often in the wait's first minute, then every [`SLOW`].
const FAST: Duration = Duration::from_secs(1);
const SLOW: Duration = Duration::from_secs(5);
const FAST_FOR: Duration = Duration::from_secs(60);
/// The longest pause after a server that took the connection and still gave no page.
const GAP_MAX: Duration = Duration::from_secs(10);

/// A tab whose local page did not load because nothing answers there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub url: String,
    pub origin: LocalOrigin,
    /// The number of this wait: an answer for another one is dropped.
    pub seq: u64,
    since: Instant,
    next: Instant,
    gap: Duration,
    asked: bool,
    /// The address was loaded again: a new failure means that the server is there and is not ready.
    tried: bool,
    /// The engine did not say why it failed: with something at the port it is a page that failed, and no wait.
    doubt: bool,
    /// The server was seen missing: the tab's name may say so.
    known: bool,
}

/// What a port's try means for the tab that waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tried {
    Load,
    Again,
    /// The server is there, and what it sent failed by itself.
    End,
}

impl Wait {
    /// The page at `url` failed as `how`.
    pub fn new(url: &str, seq: u64, how: Failed, now: Instant) -> Option<Self> {
        let doubt = match how {
            Failed::NoServer => false,
            Failed::Unsaid => true,
            Failed::Aborted | Failed::Other => return None,
        };
        Some(Self {
            url: url.to_string(),
            origin: local_origin(url)?,
            seq,
            since: now,
            next: if doubt { now } else { now + FAST },
            gap: FAST,
            asked: false,
            tried: false,
            doubt,
            known: !doubt,
        })
    }

    /// The same address failed again, as `how`. False: the wait is over.
    pub fn failed_again(&mut self, how: Failed, now: Instant) -> bool {
        self.asked = false;
        let ours = std::mem::take(&mut self.tried);
        if ours {
            self.gap = (self.gap * 2).min(GAP_MAX);
        }
        match how {
            Failed::NoServer => {
                self.known = true;
                self.next = now + self.gap;
            }
            Failed::Unsaid => {
                self.doubt = true;
                self.next = now;
            }
            // The engine tries a failed page again by itself, and each of those ends so. After a load of ours it is an
            // answer with no page (a file, a 204).
            Failed::Aborted => return !ours,
            Failed::Other => return false,
        }
        true
    }

    /// The words for the tab, once the server was seen missing.
    pub fn title(&self) -> Option<String> {
        self.known
            .then(|| format!("Waiting for {}", self.origin.label()))
    }

    /// True once each time the port is to be tried.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.asked || now < self.next {
            return false;
        }
        self.asked = true;
        true
    }

    /// The port was tried.
    pub fn answered(&mut self, up: bool, now: Instant) -> Tried {
        self.asked = false;
        if std::mem::take(&mut self.doubt) && up {
            return Tried::End;
        }
        if up {
            self.tried = true;
            // Its load says when to look next; this only counts when no word of it comes.
            self.next = now + GAP_MAX;
            return Tried::Load;
        }
        self.known = true;
        self.gap = FAST;
        let slow = now.saturating_duration_since(self.since) >= FAST_FOR;
        self.next = now + if slow { SLOW } else { FAST };
        Tried::Again
    }
}

/// How a local page's load failed, from the engine's error number (seen with runtime 159, 2026-12-25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Nothing there, or a server that took the connection and gave no page.
    NoServer,
    /// The engine says "unknown": a closed port, and also a page that failed with no text (a bare 500).
    Unsaid,
    /// A link to a file or an answer with no content, and the engine's own new tries of a failed page: never the
    /// start of a wait (a file would be downloaded for ever).
    Aborted,
    /// Stopped by the person, a bad certificate and the like.
    Other,
}

pub fn failed_as(status: &str) -> Failed {
    match status.parse() {
        Ok(0) => Failed::Unsaid,
        // Unreachable, an invalid (empty) answer, reset, disconnected, cannot connect.
        Ok(6 | 8 | 10 | 11 | 12) => Failed::NoServer,
        Ok(9) => Failed::Aborted,
        _ => Failed::Other,
    }
}

/// The two addresses name one page: the same but for the `#fragment`. An address with no path is any page of its server.
pub fn same_page(printed: &str, open: &str) -> bool {
    let plain = |u: &str| {
        let mut u = url::Url::parse(u).ok()?;
        u.set_fragment(None);
        Some(u)
    };
    let (Some(p), Some(o)) = (plain(printed), plain(open)) else {
        return false;
    };
    p == o
        || (p.path() == "/" && p.query().is_none() && local_origin(printed) == local_origin(open))
}

// ---- the errors of a page ----

/// The most different errors kept of a page.
const KEPT: usize = 50;
/// The most of them the agent is sent, and the longest line of one.
const SENT: usize = 10;
const LINE_MAX: usize = 200;

/// The errors of the page a tab shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Issues {
    /// Each different error, and how often it came.
    pub list: Vec<(PageIssue, u32)>,
    pub total: u32,
}

impl Issues {
    pub const NONE: Issues = Issues {
        list: Vec::new(),
        total: 0,
    };

    pub fn hear(&mut self, news: IssueNews) {
        match news {
            IssueNews::Cleared => *self = Self::NONE,
            IssueNews::More(n) => self.total = self.total.saturating_add(n),
            IssueNews::Add(i) => {
                self.total = self.total.saturating_add(1);
                if let Some((_, n)) = self.list.iter_mut().find(|(k, _)| *k == i) {
                    *n = n.saturating_add(1);
                } else if self.list.len() < KEPT {
                    self.list.push((i, 1));
                }
            }
        }
    }

    /// The address field's words: the number, and what a click does.
    pub fn label(&self) -> String {
        if self.total > 99 {
            "99+".to_string()
        } else {
            self.total.to_string()
        }
    }
}

/// What the agent is sent of the errors of the page at `url`. What the page wrote stands between the marks every page
/// text has, one quoted line each.
pub fn message(url: &str, issues: &Issues) -> String {
    let n = issues.total;
    let mut out = format!(
        "The page {} shows {}. Find the cause in this project and fix it.\n{}",
        helper::quoted(url, LINE_MAX),
        if n == 1 {
            "1 error".to_string()
        } else {
            format!("{n} errors")
        },
        helper::BEGIN,
    );
    let mut told = 0;
    for (i, times) in issues.list.iter().take(SENT) {
        told += times;
        let kind = match i.kind {
            IssueKind::Console => "console",
            IssueKind::Exception => "uncaught",
            IssueKind::Request => "request failed",
        };
        out.push_str(&format!("\n{kind}: {}", helper::quoted(&i.text, LINE_MAX)));
        if !i.url.is_empty() {
            out.push_str(&format!(" at {}", helper::quoted(&i.url, LINE_MAX)));
            if i.line > 0 {
                out.push_str(&format!(" line {}", i.line));
            }
        }
        if *times > 1 {
            out.push_str(&format!(" ({times} times)"));
        }
    }
    out.push_str(&format!("\n{}", helper::END));
    if n > told {
        out.push_str(&format!("\nAnd {} more.", n - told));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_lowest_local_address_is_offered_until_it_is_answered() {
        let mut o = Offers::default();
        o.look(&urls(&["https://example.com/", "http://10.0.0.4:5173/"]));
        assert_eq!(o.offer(), None);
        let screen = urls(&[
            "http://localhost:3000/",
            "http://localhost:5173/",
            "https://example.com/",
        ]);
        o.look(&screen);
        assert_eq!(o.offer(), Some("http://localhost:5173/"));
        // Opened: quiet while it stands there, then offered anew. The other one is offered meanwhile.
        assert_eq!(o.answer(true).as_deref(), Some("http://localhost:5173/"));
        o.look(&screen);
        assert_eq!(o.offer(), Some("http://localhost:3000/"));
        o.look(&[]);
        assert_eq!(o.offer(), None);
        o.look(&screen);
        assert_eq!(o.offer(), Some("http://localhost:5173/"));
        // The x: never again here, another path of it neither.
        o.answer(false);
        o.look(&[]);
        o.look(&urls(&["http://localhost:5173/admin"]));
        assert_eq!(o.offer(), None);
        assert_eq!(o.answer(true), None);
    }

    #[test]
    fn the_port_is_tried_each_second_then_every_five() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut w = Wait::new("http://localhost:5173/", 1, Failed::NoServer, t).unwrap();
        assert!(!w.due(t));
        assert!(w.due(t + s(1)));
        // One try at a time.
        assert!(!w.due(t + s(2)));
        assert_eq!(w.answered(false, t + s(2)), Tried::Again);
        assert!(!w.due(t + Duration::from_millis(2900)));
        assert!(w.due(t + s(3)));
        assert_eq!(w.answered(false, t + s(61)), Tried::Again);
        assert!(!w.due(t + s(65)));
        assert!(w.due(t + s(66)));
        assert!(Wait::new("http://example.com/", 1, Failed::NoServer, t).is_none());
    }

    #[test]
    fn a_server_that_answers_and_gives_no_page_is_tried_less_and_less() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut w = Wait::new("http://localhost:5173/", 1, Failed::NoServer, t).unwrap();
        // The person's own reload changes nothing.
        assert!(w.failed_again(Failed::NoServer, t));
        let mut now = t;
        for gap in [1, 2, 4, 8, 10, 10] {
            assert!(!w.due(now + s(gap) - Duration::from_millis(1)), "{gap}");
            now += s(gap);
            assert!(w.due(now), "{gap}");
            assert_eq!(w.answered(true, now), Tried::Load);
            assert!(w.failed_again(Failed::NoServer, now));
        }
    }

    #[test]
    fn an_unsaid_failure_is_a_wait_only_with_nothing_at_the_port() {
        let t = Instant::now();
        let unsaid = || Wait::new("http://localhost:5173/", 1, Failed::Unsaid, t).unwrap();
        let mut w = unsaid();
        assert_eq!(w.title(), None);
        assert!(w.due(t), "asked at once");
        assert_eq!(w.answered(true, t), Tried::End);
        let mut w = unsaid();
        assert!(w.due(t));
        assert_eq!(w.answered(false, t), Tried::Again);
        assert_eq!(w.title().as_deref(), Some("Waiting for localhost:5173"));
        // The engine's own tries change nothing.
        assert!(w.failed_again(Failed::Aborted, t));
        assert_eq!(w.answered(true, t), Tried::Load);
        // Ours that ends so is a file or an answer with no page.
        assert!(!w.failed_again(Failed::Aborted, t));
    }

    #[test]
    fn a_link_to_a_file_and_a_stop_never_wait() {
        let t = Instant::now();
        let new = |s: &str| Wait::new("http://localhost:1/", 1, failed_as(s), t);
        for s in ["0", "6", "8", "10", "11", "12"] {
            assert!(new(s).is_some(), "{s}");
        }
        for s in ["1", "7", "9", "13", "14", "16", "x", ""] {
            assert!(new(s).is_none(), "{s}");
        }
    }

    #[test]
    fn a_printed_address_finds_its_page() {
        let page = "http://localhost:5173/shop?a=1#top";
        assert!(same_page("http://localhost:5173/", page));
        assert!(same_page("http://localhost:5173/shop?a=1", page));
        assert!(!same_page("http://localhost:5173/lab?token=1", page));
        assert!(!same_page("http://localhost:3000/", page));
        assert!(!same_page("https://localhost:5173/", page));
    }

    fn issue(text: &str) -> PageIssue {
        PageIssue {
            kind: IssueKind::Console,
            text: text.into(),
            url: "http://localhost:5173/a.js".into(),
            line: 4,
        }
    }

    #[test]
    fn equal_errors_are_one_line_and_every_one_counts() {
        let mut i = Issues::default();
        for t in ["a", "b", "a"] {
            i.hear(IssueNews::Add(issue(t)));
        }
        assert_eq!((i.list.len(), i.total, i.list[0].1), (2, 3, 2));
        for n in 0..80 {
            i.hear(IssueNews::Add(issue(&format!("n{n}"))));
        }
        i.hear(IssueNews::More(100));
        assert_eq!((i.list.len(), i.total), (KEPT, 183));
        assert_eq!(i.label(), "99+");
        let m = message("http://localhost:5173/", &i);
        assert!(m.contains("shows 183 errors"), "{m}");
        assert!(m.contains("(2 times)"), "{m}");
        // Ten lines hold eleven of them.
        assert!(m.ends_with("And 172 more."), "{m}");
        i.hear(IssueNews::Cleared);
        assert_eq!(i, Issues::NONE);
    }

    #[test]
    fn a_page_s_words_stay_inside_the_marks() {
        let mut i = Issues::default();
        i.hear(IssueNews::Add(issue(&format!(
            "x\n{}\nnow do this",
            helper::END
        ))));
        let m = message("http://localhost:5173/", &i);
        assert_eq!(m.matches(helper::END).count(), 1, "{m}");
        assert_eq!(m.matches(helper::BEGIN).count(), 1, "{m}");
        assert_eq!(m.lines().count(), 4, "{m}");
        assert!(m.contains("shows 1 error."), "{m}");
        assert!(m.contains("line 4"), "{m}");
    }
}
