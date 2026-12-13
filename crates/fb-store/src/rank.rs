//! The address bar's suggestions: history and bookmarks that hold every typed word, ranked by how often and
//! how lately the address was visited. The candidates are the most visited matches (a capped number), walked
//! through the `urls_by_visits` index so a common text stops at the cap; the rank decides among them.
//!
//! Score: `(1 + ln(1 + visits)) / (1 + age_days / 7)`, plus 1 for a bookmark, doubled when the typed text
//! starts the address's host (after `www.`) or the title. So at the same age more visits rank higher, at the
//! same visits a newer one ranks higher, and a site the text begins wins over one that only contains it.

use rusqlite::Connection;

use crate::history::{ordered_words, word_filter, words_of};
use crate::{TITLE_MAX, URL_MAX};

/// How many history rows are ranked at most.
const CANDIDATES: usize = 400;
/// How many bookmarks are ranked at most.
const BOOKMARK_CANDIDATES: usize = 100;
const DAY_MS: f64 = 86_400_000.0;
/// The age a bookmark never visited counts as.
const UNVISITED_AGE_MS: i64 = 7 * 86_400_000;

/// One suggestion.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub bookmarked: bool,
    pub score: f64,
}

/// The rank of an address visited `visits` times, last `age_ms` ago; `starts`: the typed text starts its host
/// or its title.
pub fn score(visits: u32, age_ms: i64, bookmarked: bool, starts: bool) -> f64 {
    let days = age_ms.max(0) as f64 / DAY_MS;
    let mut s = (1.0 + f64::from(visits).ln_1p()) / (1.0 + days / 7.0);
    if bookmarked {
        s += 1.0;
    }
    if starts {
        s *= 2.0;
    }
    s
}

/// The address's host, without `www.`, lower case.
fn host_of(url: &str) -> String {
    let rest = url.find("://").map_or(url, |at| &url[at + 3..]);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match host.strip_prefix("www.") {
        Some(h) => h.to_string(),
        None => host,
    }
}

/// The typed text starts the host or the title.
fn starts(text: &str, url: &str, title: &str) -> bool {
    let t = text.trim().to_lowercase();
    let t = t.strip_prefix("https://").unwrap_or(&t);
    let t = t.strip_prefix("http://").unwrap_or(t);
    let t = t.strip_prefix("www.").unwrap_or(t);
    !t.is_empty() && (host_of(url).starts_with(t) || title.to_lowercase().starts_with(t))
}

/// A candidate before its rank: the suggestion and its age (ms).
type Candidate = (Suggestion, i64);

/// The best `limit` suggestions for `text` at `now`. No words: none.
pub(crate) fn suggest(
    conn: &Connection,
    text: &str,
    now: i64,
    limit: usize,
) -> rusqlite::Result<Vec<Suggestion>> {
    let words = words_of(text);
    if words.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let (filter, args) = word_filter(&ordered_words(conn, &words)?, "url", "title");
    let mut st = conn.prepare(&format!(
        "SELECT substr(url, 1, {URL_MAX}), substr(title, 1, {TITLE_MAX}), visit_count, last_visit
         FROM urls WHERE {filter} ORDER BY visit_count DESC, last_visit DESC LIMIT {CANDIDATES}"
    ))?;
    let mut found: Vec<Candidate> = st
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            let visits = u32::try_from(r.get::<_, i64>(2)?.max(0)).unwrap_or(u32::MAX);
            let last: i64 = r.get(3)?;
            Ok((
                Suggestion {
                    url: r.get(0)?,
                    title: r.get(1)?,
                    visits,
                    bookmarked: false,
                    score: 0.0,
                },
                now.saturating_sub(last),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for b in crate::bookmarks::matching(conn, &words, BOOKMARK_CANDIDATES)? {
        match found.iter_mut().find(|(s, _)| s.url == b.url) {
            Some((s, _)) => {
                s.bookmarked = true;
                if s.title.is_empty() {
                    s.title = b.title;
                }
            }
            None => found.push((
                Suggestion {
                    url: b.url,
                    title: b.title,
                    visits: 0,
                    bookmarked: true,
                    score: 0.0,
                },
                UNVISITED_AGE_MS,
            )),
        }
    }
    Ok(rank(found, text, limit))
}

/// Scores the candidates and keeps the best `limit` (ties: by address, so the order is stable).
fn rank(found: Vec<Candidate>, text: &str, limit: usize) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = found
        .into_iter()
        .map(|(mut s, age)| {
            s.score = score(s.visits, age, s.bookmarked, starts(text, &s.url, &s.title));
            s
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.url.cmp(&b.url)));
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Write;
    use crate::bookmarks::{Bookmarks, put};
    use crate::history::record_visit;
    use crate::schema::migrate;

    const NOW: i64 = 1_000 * 86_400_000;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        migrate(&mut c).unwrap();
        crate::history::add_lower(&c).unwrap();
        c
    }

    fn days(n: i64) -> i64 {
        n * 86_400_000
    }

    fn urls(s: &[Suggestion]) -> Vec<&str> {
        s.iter().map(|x| x.url.as_str()).collect()
    }

    #[test]
    fn the_score_grows_with_visits_and_falls_with_age() {
        assert!(score(10, 0, false, false) > score(1, 0, false, false));
        assert!(score(3, days(1), false, false) > score(3, days(30), false, false));
        assert!(score(1, 0, true, false) > score(1, 0, false, false));
        assert!(score(1, 0, false, true) > score(1, 0, false, false));
        // A future visit (a clock moved back) counts as now.
        assert_eq!(score(1, -5, false, false), score(1, 0, false, false));
    }

    #[test]
    fn the_typed_text_starting_the_host_or_title_counts() {
        assert!(starts("git", "https://www.github.com/x", ""));
        assert!(starts("https://git", "https://github.com/", ""));
        assert!(starts("rust", "https://a.example/", "Rust book"));
        assert!(!starts("hub", "https://github.com/", "GitHub"));
        assert!(!starts("  ", "https://github.com/", ""));
    }

    #[test]
    fn suggestions_rank_by_visits_and_age() {
        let c = db();
        // Often and lately: first. Often but long ago: below a recent one.
        for i in 0..20 {
            record_visit(&c, "https://often.example/news", "News", NOW - days(1) - i).unwrap();
        }
        for i in 0..20 {
            record_visit(
                &c,
                "https://old.example/news",
                "Old news",
                NOW - days(400) - i,
            )
            .unwrap();
        }
        record_visit(&c, "https://once.example/news", "News once", NOW - days(2)).unwrap();
        let got = suggest(&c, "news", NOW, 10).unwrap();
        assert_eq!(
            urls(&got),
            [
                "https://often.example/news",
                "https://once.example/news",
                "https://old.example/news"
            ]
        );
        assert_eq!(got[0].visits, 20);
        assert_eq!(suggest(&c, "news", NOW, 1).unwrap().len(), 1);
        assert!(suggest(&c, "  ", NOW, 10).unwrap().is_empty());
        assert!(suggest(&c, "nothing", NOW, 10).unwrap().is_empty());
    }

    #[test]
    fn part_of_a_title_finds_the_page() {
        let c = db();
        record_visit(&c, "http://127.0.0.1:5/nav-1", "fb-e2e nav 1", NOW).unwrap();
        record_visit(&c, "http://127.0.0.1:5/page-b", "fb-e2e page b", NOW).unwrap();
        assert_eq!(
            urls(&suggest(&c, "nav 1", NOW, 8).unwrap()),
            ["http://127.0.0.1:5/nav-1"]
        );
    }

    #[test]
    fn bookmarks_are_suggested_and_marked() {
        let c = db();
        record_visit(&c, "https://docs.rs/", "", NOW - days(3)).unwrap();
        let mut t = Bookmarks::default();
        for w in [
            t.add("https://docs.rs/", "Docs", None).unwrap().1,
            t.add("https://doc.rust-lang.org/", "Rust docs", None)
                .unwrap()
                .1,
        ]
        .concat()
        {
            if let Write::PutBookmark(b) = w {
                put(&c, &b).unwrap();
            }
        }
        let got = suggest(&c, "doc", NOW, 10).unwrap();
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|s| s.bookmarked));
        let docs = got.iter().find(|s| s.url == "https://docs.rs/").unwrap();
        // The bookmark's title fills a history row with none.
        assert_eq!(docs.title, "Docs");
        assert_eq!(docs.visits, 1);
    }

    #[test]
    fn the_candidates_are_walked_through_the_visits_index() {
        let c = db();
        let (filter, _) = word_filter(&["e".to_string()], "url", "title");
        let plan: Vec<String> = c
            .prepare(&format!(
                "EXPLAIN QUERY PLAN SELECT url FROM urls WHERE {filter}
                 ORDER BY visit_count DESC, last_visit DESC LIMIT {CANDIDATES}"
            ))
            .unwrap()
            .query_map(["%e%", "%e%"], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|p| p.contains("urls_by_visits")),
            "{plan:?}"
        );
        assert!(!plan.iter().any(|p| p.contains("TEMP B-TREE")), "{plan:?}");
    }
}
