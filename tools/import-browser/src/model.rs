//! The import file (version 1) and what is counted about a read. Values are never printed: `Cookie`'s Debug leaves
//! out its name and value.

use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;

#[derive(Serialize, Clone)]
pub struct Cookie {
    pub host: String,
    pub name: String,
    pub value: String,
    pub path: String,
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: &'static str,
}

impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cookie")
            .field("host", &self.host)
            .field("secure", &self.secure)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub visits: u64,
    pub last_visit: i64,
}

#[derive(Serialize, Clone, Debug)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub folder: String,
}

#[derive(Serialize, Debug)]
pub struct Export {
    pub version: u32,
    pub source: &'static str,
    pub cookies: Vec<Cookie>,
    pub history: Vec<Visit>,
    pub bookmarks: Vec<Bookmark>,
}

/// What a read found besides the rows it kept. Numbers and fixed words only.
#[derive(Default, Debug)]
pub struct Stats {
    /// Cookie rows in the file.
    pub cookie_rows: usize,
    /// Chrome v20 (app-bound) values: counted, never copied.
    pub app_bound: usize,
    /// Values that could not be opened (no key, bad tag, not text).
    pub unreadable: usize,
    /// Firefox cookies partitioned by the top site: not copied.
    pub partitioned: usize,
    /// Firefox cookies of a container or private window (origin attributes): not copied, so they cannot replace a
    /// cookie of the same name from the normal context.
    pub other_context: usize,
    /// Notes in plain words (a locked file, a missing file).
    pub notes: Vec<String>,
}

pub fn is_web(url: &str) -> bool {
    let u = url.trim_start().as_bytes();
    let starts = |p: &str| u.len() >= p.len() && u[..p.len()].eq_ignore_ascii_case(p.as_bytes());
    starts("http://") || starts("https://")
}

/// Cookies per site (the host without its leading dot), most first.
pub fn sites(cookies: &[Cookie]) -> Vec<(String, usize)> {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for c in cookies {
        *m.entry(c.host.trim_start_matches('.').to_ascii_lowercase())
            .or_default() += 1;
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// The counts text: totals and the top 20 sites. No value, no name, no address, no title.
pub fn counts_text(e: &Export, s: &Stats) -> String {
    let mut o = String::new();
    let session = e.cookies.iter().filter(|c| c.expires.is_none()).count();
    o += &format!("source: {}\n", e.source);
    o += &format!("cookie rows in the file: {}\n", s.cookie_rows);
    o += &format!(
        "cookies that can be copied: {} ({session} session)\n",
        e.cookies.len()
    );
    let all = sites(&e.cookies);
    o += &format!("sites with cookies: {}\n", all.len());
    for (site, n) in all.iter().take(20) {
        o += &format!("  {n:5}  {site}\n");
    }
    if s.app_bound > 0 {
        o += &format!(
            "{} cookies are app-bound encrypted and cannot be copied\n",
            s.app_bound
        );
    }
    if s.unreadable > 0 {
        o += &format!("{} cookie values could not be read\n", s.unreadable);
    }
    if s.partitioned > 0 {
        o += &format!("{} partitioned cookies not copied\n", s.partitioned);
    }
    if s.other_context > 0 {
        o += &format!(
            "{} container cookies not copied (they are not the normal profile's)\n",
            s.other_context
        );
    }
    o += &format!("history rows: {}\n", e.history.len());
    o += &format!("bookmarks: {}\n", e.bookmarks.len());
    for n in &s.notes {
        o += &format!("note: {n}\n");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(host: &str, exp: Option<i64>) -> Cookie {
        Cookie {
            host: host.into(),
            name: "SECRETNAME".into(),
            value: "SECRETVALUE".into(),
            path: "/".into(),
            expires: exp,
            secure: true,
            http_only: false,
            same_site: "lax",
        }
    }

    #[test]
    fn debug_and_counts_hide_values_and_names() {
        let cs = vec![c(".a.com", None), c("a.com", Some(5)), c(".b.com", Some(5))];
        assert!(!format!("{:?}", cs[0]).contains("SECRET"));
        let e = Export {
            version: 1,
            source: "zen",
            cookies: cs,
            history: vec![],
            bookmarks: vec![],
        };
        let t = counts_text(
            &e,
            &Stats {
                app_bound: 3,
                ..Stats::default()
            },
        );
        assert!(!t.contains("SECRET"));
        assert!(t.contains("(1 session)"));
        assert!(t.contains("     2  a.com"));
        assert!(t.contains("3 cookies are app-bound encrypted and cannot be copied"));
    }

    #[test]
    fn only_web_addresses() {
        assert!(is_web("https://a.com") && is_web("HTTP://a.com"));
        assert!(
            !is_web("file:///c:/x")
                && !is_web("javascript:1")
                && !is_web("place:sort=1")
                && !is_web("about:blank")
        );
    }
}
