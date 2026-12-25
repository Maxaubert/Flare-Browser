//! History: one row per address (`urls`: its title, its number of visits and its last visit) and one row per
//! visit (`visits`), so a range of time can be deleted exactly. Search is a `LIKE` per word on the address and
//! the title (spec section 6: FTS5 only if this is too slow), walked newest first through the
//! `urls_by_last_visit` index, so a common word stops at the limit. Every row is tested word by word and a
//! row is dropped at its first miss, so the words go rarest first ([`ordered_words`]): a search of many common
//! words and one that misses tests one word per row, not all of them.

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, params, params_from_iter};

use crate::{QUERY_MAX, TITLE_MAX, URL_MAX, WORDS_MAX, cap};

/// One address in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u32,
    /// The last visit (ms since the Unix epoch).
    pub last_visit: i64,
}

/// The words of a search: split on white space, at most [`WORDS_MAX`], from at most [`QUERY_MAX`] characters.
pub fn words_of(text: &str) -> Vec<String> {
    cap(text, QUERY_MAX)
        .split_whitespace()
        .take(WORDS_MAX)
        .map(str::to_string)
        .collect()
}

/// A `LIKE` pattern that finds `word` anywhere: its own `%`, `_` and `\` are escaped (`ESCAPE '\'`).
pub(crate) fn like_pattern(word: &str) -> String {
    let mut p = String::with_capacity(word.len() + 2);
    p.push('%');
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// How many of the newest addresses [`ordered_words`] tests each word on.
const SAMPLE: usize = 500;

/// The SQL function a word with a letter outside ASCII is matched through (see [`word_filter`]).
const LOWER: &str = "fb_lower";

/// Gives `conn` the [`LOWER`] function (every connection that searches needs it).
pub(crate) fn add_lower(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_scalar_function(
        LOWER,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<Option<String>>(0)?.map(|s| s.to_lowercase())),
    )
}

/// `words` in the order a search tests them: a word another one holds is dropped (the longer one implies it;
/// this test folds ASCII case only, so it keeps a word too many rather than one too few), then the rest go by
/// how many of the newest [`SAMPLE`] addresses hold them, fewest first (ties keep the typed order).
pub(crate) fn ordered_words(conn: &Connection, words: &[String]) -> rusqlite::Result<Vec<String>> {
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    let mut kept: Vec<usize> = Vec::new();
    for (i, w) in lower.iter().enumerate() {
        let implied = lower.iter().enumerate().any(|(j, other)| {
            j != i && other.contains(w.as_str()) && (other.len() > w.len() || (other == w && j < i))
        });
        if !implied {
            kept.push(i);
        }
    }
    if kept.len() < 2 {
        return Ok(kept.into_iter().map(|i| words[i].clone()).collect());
    }
    let mut hits = Vec::with_capacity(kept.len());
    for &i in &kept {
        let (filter, args) = word_filter(std::slice::from_ref(&words[i]), "url", "title");
        let n: i64 = conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM
                 (SELECT url, title FROM urls ORDER BY last_visit DESC, last_seq DESC LIMIT {SAMPLE})
                 WHERE {filter}"
            ),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        hits.push((n, i));
    }
    hits.sort_by_key(|&(n, _)| n);
    Ok(hits.into_iter().map(|(_, i)| words[i].clone()).collect())
}

/// The `WHERE` part for `words` on the columns `url` and `title` (each word in one or the other), and its
/// parameters. No words: every row.
///
/// The bundled SQLite has no ICU, so its `LIKE` is case-blind for A to Z only (audit 2026-12-13, 12). A word with
/// any other letter is matched against the lowercased columns; an ASCII word is matched as it stands, which costs
/// no call per row.
pub(crate) fn word_filter(words: &[String], url: &str, title: &str) -> (String, Vec<String>) {
    if words.is_empty() {
        return ("1".to_string(), Vec::new());
    }
    let parts: Vec<String> = words
        .iter()
        .map(|w| {
            let (url, title) = if w.is_ascii() {
                (url.to_string(), title.to_string())
            } else {
                (format!("{LOWER}({url})"), format!("{LOWER}({title})"))
            };
            format!("({url} LIKE ? ESCAPE '\\' OR {title} LIKE ? ESCAPE '\\')")
        })
        .collect();
    let params = words
        .iter()
        .flat_map(|w| {
            let p = if w.is_ascii() {
                like_pattern(w)
            } else {
                like_pattern(&w.to_lowercase())
            };
            [p.clone(), p]
        })
        .collect();
    (parts.join(" AND "), params)
}

/// Runs `f` inside a savepoint: all of it is kept or none of it. A savepoint nests, so a caller may run
/// several of these inside its own transaction (a bulk import, a test).
pub(crate) fn atomic<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    conn.execute_batch("SAVEPOINT fb_step")?;
    match f(conn) {
        Ok(v) => {
            conn.execute_batch("RELEASE fb_step")?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO fb_step; RELEASE fb_step");
            Err(e)
        }
    }
}

/// Records a visit. An address over [`URL_MAX`] is not recorded; a title is cut to [`TITLE_MAX`]. An empty
/// title keeps the one already known.
pub(crate) fn record_visit(
    conn: &Connection,
    url: &str,
    title: &str,
    time: i64,
) -> rusqlite::Result<()> {
    if url.is_empty() || url.chars().count() > URL_MAX {
        return Ok(());
    }
    let title = cap(title, TITLE_MAX);
    atomic(conn, |tx| {
        tx.execute(
            "INSERT INTO urls (url, title) VALUES (?1, ?2)
         ON CONFLICT (url) DO UPDATE SET title = CASE WHEN ?2 = '' THEN title ELSE ?2 END",
            params![url, title],
        )?;
        let id: i64 = tx.query_row("SELECT id FROM urls WHERE url = ?1", [url], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO visits (url_id, time) VALUES (?1, ?2)",
            params![id, time],
        )?;
        let seq = tx.last_insert_rowid();
        tx.execute(
            "UPDATE urls SET visit_count = visit_count + 1,
             last_seq = CASE WHEN ?2 >= last_visit THEN ?3 ELSE last_seq END,
             last_visit = MAX(last_visit, ?2)
         WHERE id = ?1",
            params![id, time, seq],
        )?;
        Ok(())
    })
}

/// One address from another browser: how often it was visited there and when last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportVisit {
    pub url: String,
    pub title: String,
    /// The visits there (1 or more).
    pub visits: u32,
    /// The last visit (ms since the Unix epoch, above 0).
    pub last_visit: i64,
}

/// Merges rows of one address into one (visits added, the newest time, the title of the newest row that has
/// one), so a batch never holds an address twice. The order of first appearance is kept.
pub fn merge_visits(rows: Vec<ImportVisit>) -> Vec<ImportVisit> {
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<ImportVisit> = Vec::with_capacity(rows.len());
    for r in rows {
        match at.get(&r.url) {
            Some(&i) => {
                let o = &mut out[i];
                o.visits = o.visits.saturating_add(r.visits);
                if r.last_visit >= o.last_visit && !r.title.is_empty() {
                    o.title = r.title;
                }
                o.last_visit = o.last_visit.max(r.last_visit);
            }
            None => {
                at.insert(r.url.clone(), out.len());
                out.push(r);
            }
        }
    }
    out
}

/// Puts a batch of addresses from another browser in, all or none. An address the store holds keeps its title (a
/// title is taken only where the store has none) and gets the larger count and the later time, so a second run of
/// the same batch changes nothing. A row with no web address, an over-long address, no visit or no time is left out.
/// The visit row of the last time is made (once), so a range delete still finds the address.
pub(crate) fn import_visits(conn: &Connection, rows: &[ImportVisit]) -> rusqlite::Result<()> {
    atomic(conn, |tx| {
        for r in rows {
            if !crate::web_address(&r.url)
                || r.url.chars().count() > URL_MAX
                || r.visits == 0
                || r.last_visit <= 0
            {
                continue;
            }
            tx.execute(
                "INSERT INTO urls (url, title) VALUES (?1, ?2)
             ON CONFLICT (url) DO UPDATE SET title = CASE WHEN title = '' THEN ?2 ELSE title END",
                params![r.url, cap(&r.title, TITLE_MAX)],
            )?;
            let id: i64 =
                tx.query_row("SELECT id FROM urls WHERE url = ?1", [&r.url], |x| x.get(0))?;
            let there: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM visits WHERE url_id = ?1 AND time = ?2)",
                params![id, r.last_visit],
                |x| x.get(0),
            )?;
            let mut seq = None;
            if !there {
                tx.execute(
                    "INSERT INTO visits (url_id, time) VALUES (?1, ?2)",
                    params![id, r.last_visit],
                )?;
                seq = Some(tx.last_insert_rowid());
            }
            tx.execute(
                "UPDATE urls SET visit_count = MAX(visit_count, ?2),
                 last_seq = CASE WHEN ?4 IS NOT NULL AND ?3 >= last_visit THEN ?4 ELSE last_seq END,
                 last_visit = MAX(last_visit, ?3)
             WHERE id = ?1",
                params![id, i64::from(r.visits), r.last_visit, seq],
            )?;
        }
        Ok(())
    })
}

/// The page at `url` has a new title.
pub(crate) fn set_title(conn: &Connection, url: &str, title: &str) -> rusqlite::Result<()> {
    if title.is_empty() {
        return Ok(());
    }
    conn.execute(
        "UPDATE urls SET title = ?2 WHERE url = ?1",
        params![url, cap(title, TITLE_MAX)],
    )?;
    Ok(())
}

/// The history page's rows: every word of `text` in the address or the title, newest first.
pub(crate) fn search(
    conn: &Connection,
    text: &str,
    limit: usize,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    let words = ordered_words(conn, &words_of(text))?;
    let (filter, args) = word_filter(&words, "url", "title");
    // The limit is a number, written into the text (no parameter: SQLite wants an integer there).
    let sql = format!(
        "SELECT substr(url, 1, {URL_MAX}), substr(title, 1, {TITLE_MAX}), visit_count, last_visit
         FROM urls WHERE {filter} ORDER BY last_visit DESC, last_seq DESC LIMIT {limit}"
    );
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map(params_from_iter(args.iter()), |r| {
        Ok(HistoryEntry {
            url: r.get(0)?,
            title: r.get(1)?,
            visits: u32::try_from(r.get::<_, i64>(2)?.max(0)).unwrap_or(u32::MAX),
            last_visit: r.get(3)?,
        })
    })?;
    rows.collect()
}

/// The addresses visited most, the most visited first, at most `limit` (the new tab's tiles).
pub(crate) fn most_visited(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<HistoryEntry>> {
    let sql = format!(
        "SELECT substr(url, 1, {URL_MAX}), substr(title, 1, {TITLE_MAX}), visit_count, last_visit
         FROM urls ORDER BY visit_count DESC, last_visit DESC, last_seq DESC LIMIT {limit}"
    );
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map([], |r| {
        Ok(HistoryEntry {
            url: r.get(0)?,
            title: r.get(1)?,
            visits: u32::try_from(r.get::<_, i64>(2)?.max(0)).unwrap_or(u32::MAX),
            last_visit: r.get(3)?,
        })
    })?;
    rows.collect()
}

/// Deletes one address and its visits.
pub(crate) fn delete_url(conn: &Connection, url: &str) -> rusqlite::Result<()> {
    atomic(conn, |tx| {
        tx.execute(
            "DELETE FROM visits WHERE url_id IN (SELECT id FROM urls WHERE url = ?1)",
            [url],
        )?;
        tx.execute("DELETE FROM urls WHERE url = ?1", [url])?;
        Ok(())
    })
}

/// Deletes the addresses at each of `origins` (`scheme://host[:port]`) and their visits. Compared as plain text up to
/// the end of the origin, so `https://a.example.evil/` and another port stay (a `LIKE` would also read `_` and `%`).
pub(crate) fn delete_site(conn: &Connection, origins: &[String]) -> rusqlite::Result<()> {
    const OF_SITE: &str =
        "(url = ?1 OR substr(url, 1, length(?1) + 1) IN (?1 || '/', ?1 || '?', ?1 || '#'))";
    atomic(conn, |tx| {
        for origin in origins.iter().filter(|o| !o.is_empty()) {
            tx.execute(
                &format!(
                    "DELETE FROM visits WHERE url_id IN (SELECT id FROM urls WHERE {OF_SITE})"
                ),
                [origin],
            )?;
            tx.execute(&format!("DELETE FROM urls WHERE {OF_SITE}"), [origin])?;
        }
        Ok(())
    })
}

/// Deletes the visits in `from..to`. Each address touched gets its count and last visit again from the visits
/// left; one with none left goes.
pub(crate) fn delete_range(conn: &Connection, from: i64, to: i64) -> rusqlite::Result<()> {
    if to <= from {
        return Ok(());
    }
    atomic(conn, |tx| {
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS touched (id INTEGER PRIMARY KEY)",
            [],
        )?;
        tx.execute("DELETE FROM temp.touched", [])?;
        tx.execute(
        "INSERT OR IGNORE INTO temp.touched SELECT url_id FROM visits WHERE time >= ?1 AND time < ?2",
        params![from, to],
    )?;
        tx.execute(
            "DELETE FROM visits WHERE time >= ?1 AND time < ?2",
            params![from, to],
        )?;
        tx.execute(
            "DELETE FROM urls WHERE id IN (SELECT id FROM temp.touched)
             AND NOT EXISTS (SELECT 1 FROM visits WHERE visits.url_id = urls.id)",
            [],
        )?;
        tx.execute(
        "UPDATE urls SET
             visit_count = (SELECT COUNT(*) FROM visits WHERE url_id = urls.id),
             last_visit = (SELECT MAX(time) FROM visits WHERE url_id = urls.id),
             last_seq = (SELECT id FROM visits WHERE url_id = urls.id ORDER BY time DESC, id DESC LIMIT 1)
         WHERE id IN (SELECT id FROM temp.touched)",
        [],
    )?;
        tx.execute("DELETE FROM temp.touched", [])?;
        Ok(())
    })
}

/// Deletes all history. The file keeps its size until [`shrink`]. With the foreign keys on this goes row by row, which
/// takes seconds on a large file: the caller turns them off.
pub(crate) fn clear(conn: &Connection) -> rusqlite::Result<()> {
    atomic(conn, |tx| {
        tx.execute("DELETE FROM visits", [])?;
        tx.execute("DELETE FROM urls", [])?;
        Ok(())
    })
}

/// Shrinks the file to what it holds: a vacuum (it needs room on the disk for what is left), then the write-ahead log
/// is folded in and cut.
pub(crate) fn shrink(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("VACUUM")?;
    // A checkpoint answers with a row (busy, log pages, pages moved); only that it ran matters.
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        migrate(&mut c).unwrap();
        add_lower(&c).unwrap();
        c
    }

    fn urls(rows: &[HistoryEntry]) -> Vec<&str> {
        rows.iter().map(|r| r.url.as_str()).collect()
    }

    /// Audit 2026-12-13, 12: a letter outside ASCII is found in either case.
    #[test]
    fn a_search_folds_the_case_of_any_letter() {
        let c = db();
        record_visit(&c, "https://a.example/", "\u{d8}konomi i dag", 100).unwrap();
        record_visit(&c, "https://b.example/", "Sport", 200).unwrap();
        for text in ["\u{f8}konomi", "\u{d8}KONOMI", "\u{f8}konomi DAG"] {
            assert_eq!(
                urls(&search(&c, text, 10).unwrap()),
                ["https://a.example/"],
                "{text}"
            );
        }
        assert!(search(&c, "\u{e5}konomi", 10).unwrap().is_empty());
    }

    #[test]
    fn the_most_visited_come_first_and_the_newest_wins_a_tie() {
        let c = db();
        record_visit(&c, "https://a.example/", "A", 100).unwrap();
        record_visit(&c, "https://b.example/", "B", 200).unwrap();
        record_visit(&c, "https://c.example/", "C", 300).unwrap();
        record_visit(&c, "https://a.example/", "A", 400).unwrap();
        let rows = most_visited(&c, 2).unwrap();
        let urls: Vec<_> = rows.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, ["https://a.example/", "https://c.example/"]);
    }

    #[test]
    fn visits_are_counted_per_address_and_listed_newest_first() {
        let c = db();
        record_visit(&c, "https://a.example/", "A", 100).unwrap();
        record_visit(&c, "https://b.example/", "B", 200).unwrap();
        record_visit(&c, "https://a.example/", "", 300).unwrap();
        let rows = search(&c, "", 10).unwrap();
        assert_eq!(urls(&rows), ["https://a.example/", "https://b.example/"]);
        assert_eq!(rows[0].visits, 2);
        assert_eq!(rows[0].last_visit, 300);
        // An empty title keeps the one known.
        assert_eq!(rows[0].title, "A");
    }

    #[test]
    fn visits_at_the_same_time_keep_the_order_they_came_in() {
        let c = db();
        for u in [
            "https://1.example/",
            "https://2.example/",
            "https://3.example/",
        ] {
            record_visit(&c, u, "", 50).unwrap();
        }
        assert_eq!(
            urls(&search(&c, "", 10).unwrap()),
            [
                "https://3.example/",
                "https://2.example/",
                "https://1.example/"
            ]
        );
    }

    #[test]
    fn a_title_change_is_kept_and_an_over_long_address_is_not_recorded() {
        let c = db();
        record_visit(&c, "https://a.example/", "Old", 1).unwrap();
        set_title(&c, "https://a.example/", "New").unwrap();
        set_title(&c, "https://a.example/", "").unwrap();
        assert_eq!(search(&c, "", 10).unwrap()[0].title, "New");
        let long = format!("https://a.example/{}", "x".repeat(URL_MAX));
        record_visit(&c, &long, "L", 2).unwrap();
        assert_eq!(search(&c, "", 10).unwrap().len(), 1);
        let title = "t".repeat(TITLE_MAX + 50);
        record_visit(&c, "https://b.example/", &title, 3).unwrap();
        assert_eq!(
            search(&c, "", 10).unwrap()[0].title.chars().count(),
            TITLE_MAX
        );
    }

    #[test]
    fn search_needs_every_word_in_the_address_or_the_title() {
        let c = db();
        record_visit(&c, "https://rust-lang.org/learn", "Learn Rust", 1).unwrap();
        record_visit(&c, "https://news.example/", "Rust news", 2).unwrap();
        record_visit(&c, "https://other.example/", "Other", 3).unwrap();
        assert_eq!(
            urls(&search(&c, "rust", 10).unwrap()),
            ["https://news.example/", "https://rust-lang.org/learn"]
        );
        assert_eq!(
            urls(&search(&c, "RUST learn", 10).unwrap()),
            ["https://rust-lang.org/learn"]
        );
        assert!(search(&c, "rust nothing", 10).unwrap().is_empty());
        assert_eq!(search(&c, "", 2).unwrap().len(), 2);
    }

    #[test]
    fn the_like_wildcards_in_a_search_are_plain_characters() {
        let c = db();
        record_visit(&c, "https://a.example/100%", "Full", 1).unwrap();
        record_visit(&c, "https://a.example/1000", "Thousand", 2).unwrap();
        record_visit(&c, "https://a.example/a_b", "Under", 3).unwrap();
        record_visit(&c, "https://a.example/axb", "Cross", 4).unwrap();
        assert_eq!(
            urls(&search(&c, "100%", 10).unwrap()),
            ["https://a.example/100%"]
        );
        assert_eq!(
            urls(&search(&c, "a_b", 10).unwrap()),
            ["https://a.example/a_b"]
        );
        assert_eq!(like_pattern(r"a\b"), r"%a\\b%");
    }

    #[test]
    fn delete_one_address_removes_it_and_its_visits() {
        let c = db();
        record_visit(&c, "https://a.example/", "A", 1).unwrap();
        record_visit(&c, "https://a.example/", "A", 2).unwrap();
        record_visit(&c, "https://b.example/", "B", 3).unwrap();
        delete_url(&c, "https://a.example/").unwrap();
        assert_eq!(urls(&search(&c, "", 10).unwrap()), ["https://b.example/"]);
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn delete_a_site_keeps_lookalikes_and_other_ports() {
        let c = db();
        let gone = [
            "https://a.example",
            "https://a.example/",
            "https://a.example/x?y=1",
            "https://a.example?q",
            "https://a.example#f",
            "http://a.example/",
        ];
        let kept = [
            "https://a.example.evil/",
            "https://a.example:8443/",
            "https://b.a.example/",
            "https://b.example/?u=https://a.example/",
        ];
        for u in gone.iter().chain(&kept) {
            record_visit(&c, u, "t", 100).unwrap();
        }
        delete_site(&c, &["https://a.example".into(), "http://a.example".into()]).unwrap();
        let mut left: Vec<String> = search(&c, "", 50)
            .unwrap()
            .into_iter()
            .map(|r| r.url)
            .collect();
        left.sort();
        let mut want: Vec<String> = kept.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(left, want);
        let visits: i64 = c
            .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(visits, 4);
        // Nothing named: nothing goes.
        delete_site(&c, &[String::new()]).unwrap();
        assert_eq!(search(&c, "", 50).unwrap().len(), 4);
    }

    #[test]
    fn delete_a_range_keeps_the_visits_outside_it() {
        let c = db();
        record_visit(&c, "https://a.example/", "A", 100).unwrap();
        record_visit(&c, "https://a.example/", "A", 500).unwrap();
        record_visit(&c, "https://b.example/", "B", 450).unwrap();
        record_visit(&c, "https://c.example/", "C", 900).unwrap();
        delete_range(&c, 400, 600).unwrap();
        let rows = search(&c, "", 10).unwrap();
        // b had only a visit in the range; a keeps its older one; c is after the range.
        assert_eq!(urls(&rows), ["https://c.example/", "https://a.example/"]);
        assert_eq!(rows[1].visits, 1);
        assert_eq!(rows[1].last_visit, 100);
        // An empty or a reversed range does nothing.
        delete_range(&c, 900, 900).unwrap();
        delete_range(&c, 1000, 0).unwrap();
        assert_eq!(search(&c, "", 10).unwrap().len(), 2);
    }

    #[test]
    fn clear_removes_every_row() {
        let c = db();
        record_visit(&c, "https://a.example/", "A", 1).unwrap();
        clear(&c).unwrap();
        assert!(search(&c, "", 10).unwrap().is_empty());
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn words_are_capped() {
        assert_eq!(words_of("  a  b "), ["a", "b"]);
        assert_eq!(words_of(&"w ".repeat(50)).len(), WORDS_MAX);
        assert!(words_of("").is_empty());
    }

    #[test]
    fn the_words_go_rarest_first_and_an_implied_one_is_dropped() {
        let c = db();
        for i in 0..50 {
            record_visit(
                &c,
                &format!("https://site.example/page/{i}"),
                &format!("Common title {i}"),
                i,
            )
            .unwrap();
        }
        record_visit(&c, "https://rare.example/", "Common title", 100).unwrap();
        let w = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            ordered_words(&c, &w(&["common", "site", "zzzz", "rare"])).unwrap(),
            w(&["zzzz", "rare", "site", "common"])
        );
        // "e" is in "example", "Common" in "common" (ASCII case folds); a repeat goes too.
        assert_eq!(
            ordered_words(&c, &w(&["e", "example", "Common", "common", "example"])).unwrap(),
            w(&["example", "Common"])
        );
        assert_eq!(ordered_words(&c, &w(&["one"])).unwrap(), w(&["one"]));
        assert!(ordered_words(&c, &[]).unwrap().is_empty());
        // The search still needs every word.
        assert_eq!(search(&c, "rare common", 10).unwrap().len(), 1);
        assert!(search(&c, "rare common zzzz", 10).unwrap().is_empty());
    }

    fn iv(url: &str, title: &str, visits: u32, last: i64) -> ImportVisit {
        ImportVisit {
            url: url.into(),
            title: title.into(),
            visits,
            last_visit: last,
        }
    }

    #[test]
    fn an_imported_address_keeps_its_count_and_time() {
        let c = db();
        import_visits(&c, &[iv("https://a.example/", "A", 7, 5000)]).unwrap();
        let rows = search(&c, "", 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].visits, 7);
        assert_eq!(rows[0].last_visit, 5000);
        assert_eq!(rows[0].title, "A");
    }

    #[test]
    fn the_same_batch_twice_changes_nothing() {
        let c = db();
        let batch = [
            iv("https://a.example/", "A", 7, 5000),
            iv("https://b.example/", "B", 1, 4000),
        ];
        import_visits(&c, &batch).unwrap();
        import_visits(&c, &batch).unwrap();
        let rows = search(&c, "", 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].visits, 7, "not doubled");
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "one visit row each, not four");
    }

    #[test]
    fn an_imported_address_the_store_has_keeps_its_title_and_takes_the_larger_numbers() {
        let c = db();
        record_visit(&c, "https://a.example/", "Mine", 9000).unwrap();
        import_visits(&c, &[iv("https://a.example/", "Theirs", 4, 5000)]).unwrap();
        let rows = search(&c, "", 10).unwrap();
        assert_eq!(rows[0].title, "Mine");
        assert_eq!(rows[0].visits, 4, "the larger of 1 and 4");
        assert_eq!(rows[0].last_visit, 9000, "the later time");
        // A store row with no title takes the imported one.
        record_visit(&c, "https://b.example/", "", 100).unwrap();
        import_visits(&c, &[iv("https://b.example/", "Theirs", 1, 50)]).unwrap();
        let b = search(&c, "b.example", 10).unwrap();
        assert_eq!(b[0].title, "Theirs");
    }

    #[test]
    fn an_imported_row_that_is_not_a_web_page_or_has_no_visit_is_left_out() {
        let c = db();
        import_visits(
            &c,
            &[
                iv("file:///C:/x", "x", 1, 10),
                iv("javascript:alert(1)", "x", 1, 10),
                iv("https://a.example/", "x", 0, 10),
                iv("https://b.example/", "x", 1, 0),
                iv("https://ok.example/", "ok", 1, 10),
            ],
        )
        .unwrap();
        let rows = search(&c, "", 10).unwrap();
        assert_eq!(urls(&rows), ["https://ok.example/"]);
    }

    #[test]
    fn an_imported_address_can_be_deleted_by_its_time() {
        let c = db();
        import_visits(&c, &[iv("https://a.example/", "A", 7, 5000)]).unwrap();
        delete_range(&c, 4000, 6000).unwrap();
        assert!(search(&c, "", 10).unwrap().is_empty());
    }

    #[test]
    fn rows_of_one_address_in_a_batch_are_merged() {
        let merged = merge_visits(vec![
            iv("https://a.example/", "Old", 2, 100),
            iv("https://b.example/", "B", 1, 50),
            iv("https://a.example/", "New", 3, 300),
            iv("https://a.example/", "", 1, 200),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].url, "https://a.example/");
        assert_eq!(merged[0].visits, 6);
        assert_eq!(merged[0].last_visit, 300);
        assert_eq!(merged[0].title, "New");
        assert_eq!(merged[1].url, "https://b.example/");
    }
}
