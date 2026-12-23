//! The import file (docs/downloads-popup-and-import.md, part 2): the one contract between the by-hand import tool
//! and the app's `--import-file` entry. JSON, UTF-8, `version` 1:
//!
//! ```text
//! { "version": 1, "source": "zen" | "chrome",
//!   "cookies":   [ { host, name, value, path, expires (unix seconds or null), secure, http_only, same_site } ],
//!   "history":   [ { url, title, visits, last_visit (unix ms) } ],
//!   "bookmarks": [ { url, title, folder } ] }
//! ```
//!
//! This file is pure: it turns bytes into checked records and counts, and the report's JSON. It touches no disk
//! and no engine, so every rejection has a unit test. The file holds secrets (cookie values): nothing here prints,
//! logs or keeps a value in a count or a reason, and a reason is always one of a fixed set of words.
//!
//! A bad file is refused whole ([`Reject`]): wrong version or source, not JSON, a list that is not a list, a list
//! over its limit. A bad record is left out and counted by reason ([`Skipped`]); the rest goes in.

use std::collections::BTreeMap;

use fb_store::{ImportBookmark, ImportVisit, TITLE_MAX, URL_MAX, merge_visits, web_address};
use fb_web::{CookieSameSite, ImportCookie};
use serde_json::Value;

/// The file's version this build reads.
pub const VERSION: i64 = 1;
/// The largest file read (bytes). A larger one is refused unread and left where it is.
pub const FILE_MAX: u64 = 64 * 1024 * 1024;
/// The most records of each kind. A file over a limit is refused whole, never cut.
pub const COOKIES_MAX: usize = 100_000;
pub const HISTORY_MAX: usize = 600_000;
pub const BOOKMARKS_MAX: usize = 100_000;

/// The longest cookie name, and the longest name and value together (bytes; Chrome's own limit is 4096).
const NAME_MAX: usize = 256;
const PAIR_MAX: usize = 4096;
const PATH_MAX: usize = 1024;
const HOST_MAX: usize = 253;
/// The latest expiry taken (year 9999, Unix seconds).
const EXPIRES_MAX: f64 = 253_402_300_799.0;
/// How far past now a last visit may be before it is held at now (ms): clocks differ a little.
const FUTURE_SLACK_MS: i64 = 86_400_000;
/// The most visits one address may claim.
const VISITS_MAX: u64 = 10_000_000;

/// Where the records come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Zen,
    Chrome,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Source::Zen => "zen",
            Source::Chrome => "chrome",
        }
    }
}

/// Why a whole file is refused. Each is a fixed word for the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    NotJson,
    Version,
    Source,
    /// The top level is not an object, or a list is not a list.
    Shape,
    TooMany(&'static str),
}

impl Reject {
    pub fn word(self) -> &'static str {
        match self {
            Reject::NotJson => "not-json",
            Reject::Version => "wrong-version",
            Reject::Source => "wrong-source",
            Reject::Shape => "wrong-shape",
            Reject::TooMany("cookies") => "too-many-cookies",
            Reject::TooMany("history") => "too-many-history",
            Reject::TooMany(_) => "too-many-bookmarks",
        }
    }
}

/// The records left out, by kind and reason.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub cookies: BTreeMap<&'static str, usize>,
    pub history: BTreeMap<&'static str, usize>,
    pub bookmarks: BTreeMap<&'static str, usize>,
}

fn bump(map: &mut BTreeMap<&'static str, usize>, reason: &'static str) {
    *map.entry(reason).or_insert(0) += 1;
}

/// A checked file.
#[derive(Clone, Debug)]
pub struct Parsed {
    pub source: Source,
    /// Records in the file, before any check.
    pub cookies_in_file: usize,
    pub history_in_file: usize,
    pub bookmarks_in_file: usize,
    /// The records that passed, duplicates merged. Cookie values are in here: never print this.
    pub cookies: Vec<ImportCookie>,
    pub visits: Vec<ImportVisit>,
    pub bookmarks: Vec<ImportBookmark>,
    pub skipped: Skipped,
}

impl Parsed {
    /// How many of the cookies are session cookies.
    pub fn session_cookies(&self) -> usize {
        self.cookies.iter().filter(|c| c.expires.is_none()).count()
    }

    /// The cookies per site (the host without its leading dot), by name of site. Site names only.
    pub fn cookie_sites(&self) -> BTreeMap<String, usize> {
        let mut sites = BTreeMap::new();
        for c in &self.cookies {
            *sites
                .entry(c.host.trim_start_matches('.').to_string())
                .or_insert(0) += 1;
        }
        sites
    }
}

/// Reads and checks a file's bytes. `now_s` is the time now in Unix seconds (expired cookies are dropped by it).
pub fn parse(bytes: &[u8], now_s: i64) -> Result<Parsed, Reject> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Reject::NotJson)?;
    let Some(root) = root.as_object() else {
        return Err(Reject::Shape);
    };
    if root.get("version").and_then(Value::as_i64) != Some(VERSION) {
        return Err(Reject::Version);
    }
    let source = match root.get("source").and_then(Value::as_str) {
        Some("zen") => Source::Zen,
        Some("chrome") => Source::Chrome,
        _ => return Err(Reject::Source),
    };
    let list = |key: &str, max: usize, kind: &'static str| -> Result<&[Value], Reject> {
        match root.get(key) {
            None | Some(Value::Null) => Ok(&[]),
            Some(Value::Array(a)) if a.len() <= max => Ok(a),
            Some(Value::Array(_)) => Err(Reject::TooMany(kind)),
            Some(_) => Err(Reject::Shape),
        }
    };
    let cookies = list("cookies", COOKIES_MAX, "cookies")?;
    let history = list("history", HISTORY_MAX, "history")?;
    let bookmarks = list("bookmarks", BOOKMARKS_MAX, "bookmarks")?;

    let mut skipped = Skipped::default();
    let cookie_list = take_cookies(cookies, now_s, &mut skipped.cookies);
    let visits = take_history(history, now_s.saturating_mul(1000), &mut skipped.history);
    let bookmark_list = take_bookmarks(bookmarks, &mut skipped.bookmarks);
    Ok(Parsed {
        source,
        cookies_in_file: cookies.len(),
        history_in_file: history.len(),
        bookmarks_in_file: bookmarks.len(),
        cookies: cookie_list,
        visits,
        bookmarks: bookmark_list,
        skipped,
    })
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A control character (any C0, DEL or C1): never in a name, value, host, path or address.
fn has_control(s: &str) -> bool {
    s.chars().any(char::is_control)
}

/// A host as the cookie jar keeps it: one optional leading dot, then labels of letters, digits, `-` and `_`. A
/// name outside ASCII must come as punycode.
fn host_ok(host: &str) -> bool {
    let bare = host.strip_prefix('.').unwrap_or(host);
    !bare.is_empty()
        && host.len() <= HOST_MAX
        && bare.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && !has_control(name)
        && !name
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ';' | '=' | ',' | '"'))
}

fn same_site_of(word: &str) -> Option<CookieSameSite> {
    match word {
        "none" => Some(CookieSameSite::None),
        "lax" => Some(CookieSameSite::Lax),
        "strict" => Some(CookieSameSite::Strict),
        "unspecified" => Some(CookieSameSite::Unspecified),
        _ => None,
    }
}

/// One cookie record, or the reason it is left out.
fn cookie_of(v: &Value, now_s: i64) -> Result<ImportCookie, &'static str> {
    if !v.is_object() {
        return Err("malformed");
    }
    let (Some(host), Some(name), Some(value), Some(path)) = (
        text(v, "host"),
        text(v, "name"),
        text(v, "value"),
        text(v, "path"),
    ) else {
        return Err("malformed");
    };
    let (Some(secure), Some(http_only), Some(same_site)) = (
        v.get("secure").and_then(Value::as_bool),
        v.get("http_only").and_then(Value::as_bool),
        text(v, "same_site"),
    ) else {
        return Err("malformed");
    };
    let expires = match v.get("expires") {
        Some(Value::Null) => None,
        Some(n) if n.is_number() => {
            let e = n.as_f64().filter(|e| e.is_finite()).ok_or("bad-expiry")?;
            if e <= now_s as f64 {
                return Err("expired");
            }
            if e > EXPIRES_MAX {
                return Err("bad-expiry");
            }
            Some(e)
        }
        _ => return Err("malformed"),
    };
    let host = host.to_ascii_lowercase();
    if !host_ok(&host) {
        return Err("bad-host");
    }
    if !name_ok(name) {
        return Err("bad-name");
    }
    if has_control(value) || value.contains(';') {
        return Err("bad-value");
    }
    if !path.starts_with('/') || has_control(path) || path.contains(';') {
        return Err("bad-path");
    }
    if name.len() > NAME_MAX || path.len() > PATH_MAX || name.len() + value.len() > PAIR_MAX {
        return Err("too-long");
    }
    let mut same_site = same_site_of(same_site).ok_or("bad-same-site")?;
    // The engine refuses SameSite=None without Secure, and Firefox's default (0, "none") is often exactly that: the
    // nearest the engine accepts is its own default.
    if same_site == CookieSameSite::None && !secure {
        same_site = CookieSameSite::Unspecified;
    }
    Ok(ImportCookie {
        host,
        name: name.to_string(),
        value: value.to_string(),
        path: path.to_string(),
        expires,
        secure,
        http_only,
        same_site,
    })
}

/// The cookies that pass. A cookie of the same host, name and path as an earlier one replaces it (the jar holds one
/// per key); the replaced one is counted as `duplicate`.
fn take_cookies(
    raw: &[Value],
    now_s: i64,
    skipped: &mut BTreeMap<&'static str, usize>,
) -> Vec<ImportCookie> {
    let mut at: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let mut out: Vec<ImportCookie> = Vec::with_capacity(raw.len());
    for v in raw {
        match cookie_of(v, now_s) {
            Ok(c) => {
                let key = (c.host.clone(), c.name.clone(), c.path.clone());
                match at.get(&key) {
                    Some(&i) => {
                        out[i] = c;
                        bump(skipped, "duplicate");
                    }
                    None => {
                        at.insert(key, out.len());
                        out.push(c);
                    }
                }
            }
            Err(why) => bump(skipped, why),
        }
    }
    out
}

/// An address that may be kept: `http` or `https`, within the store's limit, with no control character or space.
fn address_ok(url: &str) -> Result<(), &'static str> {
    if !web_address(url) {
        return Err("not-web");
    }
    if url.chars().count() > URL_MAX {
        return Err("too-long");
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("malformed");
    }
    Ok(())
}

/// A title with its control characters made spaces, cut to the store's limit.
fn title_of(v: &Value) -> String {
    let t = v.get("title").and_then(Value::as_str).unwrap_or("");
    let t: String = t
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    fb_store::cap(t.trim(), TITLE_MAX).to_string()
}

fn take_history(
    raw: &[Value],
    now_ms: i64,
    skipped: &mut BTreeMap<&'static str, usize>,
) -> Vec<ImportVisit> {
    let mut rows = Vec::with_capacity(raw.len());
    for v in raw {
        let Some(url) = text(v, "url") else {
            bump(skipped, "malformed");
            continue;
        };
        if let Err(why) = address_ok(url) {
            bump(skipped, why);
            continue;
        }
        let Some(visits) = v
            .get("visits")
            .and_then(Value::as_u64)
            .filter(|n| *n >= 1)
            .map(|n| n.min(VISITS_MAX))
        else {
            bump(skipped, "bad-count");
            continue;
        };
        let Some(last) = v
            .get("last_visit")
            .and_then(Value::as_i64)
            .filter(|t| *t > 0)
        else {
            bump(skipped, "bad-time");
            continue;
        };
        let last = if last > now_ms.saturating_add(FUTURE_SLACK_MS) {
            now_ms
        } else {
            last
        };
        rows.push(ImportVisit {
            url: url.to_string(),
            title: title_of(v),
            visits: u32::try_from(visits).unwrap_or(u32::MAX),
            last_visit: last,
        });
    }
    let before = rows.len();
    let rows = merge_visits(rows);
    for _ in rows.len()..before {
        bump(skipped, "duplicate");
    }
    rows
}

fn take_bookmarks(
    raw: &[Value],
    skipped: &mut BTreeMap<&'static str, usize>,
) -> Vec<ImportBookmark> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        let Some(url) = text(v, "url") else {
            bump(skipped, "malformed");
            continue;
        };
        if let Err(why) = address_ok(url) {
            bump(skipped, why);
            continue;
        }
        if !seen.insert(url.to_string()) {
            bump(skipped, "duplicate");
            continue;
        }
        let folder: String = text(v, "folder")
            .unwrap_or("")
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        out.push(ImportBookmark {
            url: url.to_string(),
            title: title_of(v),
            folder: fb_store::cap(folder.trim(), TITLE_MAX).to_string(),
        });
    }
    out
}

/// What an import did, for the report: counts only. `None` fields are not known (a dry run, or a part that did
/// not run).
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub dry_run: bool,
    /// The file was removed from the disk.
    pub file_deleted: bool,
    /// A fixed word when the run failed.
    pub error: Option<&'static str>,
    pub cookies_applied: Option<usize>,
    pub cookies_refused: Option<usize>,
    pub history_written: Option<usize>,
    pub bookmarks: Option<fb_store::BookmarkImport>,
    /// The engine's processes ended on their own after the cookies went in (so the jar was written out).
    pub engine_ended: Option<bool>,
}

impl Outcome {
    /// The engine answered for the cookies: the counts, and whether that is a success. The jar is written as the engine
    /// ends, so only an end that was seen counts: not ended is a failure, and so is not known (`None`). Any refused
    /// cookie is a failure too (a login may be missing), though the ones taken stay in. An earlier error keeps its word.
    pub fn cookies_went_in(&mut self, added: usize, refused: usize, ended: Option<bool>) {
        self.cookies_applied = Some(added);
        self.cookies_refused = Some(refused);
        self.engine_ended = ended;
        let why = match ended {
            Some(false) => "engine-did-not-end",
            None => "engine-end-unknown",
            Some(true) if refused > 0 => "cookies-refused",
            Some(true) => return,
        };
        self.error.get_or_insert(why);
    }
}

fn counts(map: &BTreeMap<&'static str, usize>) -> Value {
    Value::Object(
        map.iter()
            .map(|(k, v)| ((*k).to_string(), Value::from(*v)))
            .collect(),
    )
}

fn opt(n: Option<usize>) -> Value {
    n.map_or(Value::Null, Value::from)
}

/// The report: counts and site names, never a value, an address, a title or a cookie name.
pub fn report(parsed: Option<&Parsed>, why: Option<Reject>, o: &Outcome) -> Value {
    let error = o.error.or(why.map(Reject::word));
    let mut r = serde_json::json!({
        "version": 1,
        "mode": if o.dry_run { "dry-run" } else { "import" },
        "ok": error.is_none(),
        "error": error,
        "file_deleted": o.file_deleted,
    });
    let Some(p) = parsed else { return r };
    let book = o.bookmarks.unwrap_or_default();
    let done = o.bookmarks.is_some();
    r["source"] = p.source.word().into();
    r["cookies"] = serde_json::json!({
        "in_file": p.cookies_in_file,
        "valid": p.cookies.len(),
        "session": p.session_cookies(),
        "applied": opt(o.cookies_applied),
        "refused": opt(o.cookies_refused),
        "engine_ended": o.engine_ended,
        "sites": p.cookie_sites(),
    });
    r["history"] = serde_json::json!({
        "in_file": p.history_in_file,
        "addresses": p.visits.len(),
        "written": opt(o.history_written),
    });
    r["bookmarks"] = serde_json::json!({
        "in_file": p.bookmarks_in_file,
        "valid": p.bookmarks.len(),
        "added": if done { Value::from(book.added) } else { Value::Null },
        "already_there": if done { Value::from(book.merged) } else { Value::Null },
        "rejected": if done { Value::from(book.rejected) } else { Value::Null },
        "folders_made": if done { Value::from(book.folders_added) } else { Value::Null },
    });
    r["skipped"] = serde_json::json!({
        "cookies": counts(&p.skipped.cookies),
        "history": counts(&p.skipped.history),
        "bookmarks": counts(&p.skipped.bookmarks),
    });
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;

    fn file(cookies: Value, history: Value, bookmarks: Value) -> Vec<u8> {
        json!({"version": 1, "source": "zen", "cookies": cookies, "history": history, "bookmarks": bookmarks})
            .to_string()
            .into_bytes()
    }

    fn cookie() -> Value {
        json!({"host": ".example.com", "name": "sid", "value": "abc123", "path": "/",
               "expires": NOW + 1000, "secure": true, "http_only": true, "same_site": "lax"})
    }

    fn with(base: &Value, key: &str, v: Value) -> Value {
        let mut c = base.clone();
        c[key] = v;
        c
    }

    fn cookie_skips(c: Value) -> BTreeMap<&'static str, usize> {
        let p = parse(&file(json!([c]), json!([]), json!([])), NOW).unwrap();
        assert!(p.cookies.is_empty(), "{:?}", p.cookies);
        p.skipped.cookies
    }

    fn reason(c: Value) -> &'static str {
        cookie_skips(c).keys().next().copied().unwrap()
    }

    #[test]
    fn a_good_cookie_comes_through_with_all_its_fields() {
        let p = parse(&file(json!([cookie()]), json!([]), json!([])), NOW).unwrap();
        assert_eq!(p.source, Source::Zen);
        assert_eq!(p.cookies.len(), 1);
        let c = &p.cookies[0];
        assert_eq!((c.host.as_str(), c.name.as_str()), (".example.com", "sid"));
        assert_eq!((c.value.as_str(), c.path.as_str()), ("abc123", "/"));
        assert_eq!(c.expires, Some((NOW + 1000) as f64));
        assert!(c.secure && c.http_only);
        assert_eq!(c.same_site, CookieSameSite::Lax);
        assert!(p.skipped.cookies.is_empty());
    }

    #[test]
    fn a_session_cookie_stays_a_session_cookie_and_an_expired_one_is_skipped() {
        let session = with(&cookie(), "expires", Value::Null);
        let expired = with(&cookie(), "expires", json!(NOW - 1));
        let p = parse(
            &file(
                json!([session, with(&expired, "name", json!("old"))]),
                json!([]),
                json!([]),
            ),
            NOW,
        )
        .unwrap();
        assert_eq!(p.cookies.len(), 1);
        assert_eq!(p.cookies[0].expires, None);
        assert_eq!(p.session_cookies(), 1);
        assert_eq!(p.skipped.cookies.get("expired"), Some(&1));
        // Exactly now is expired too.
        assert_eq!(reason(with(&cookie(), "expires", json!(NOW))), "expired");
    }

    #[test]
    fn every_same_site_word_is_read_and_another_is_refused() {
        for (word, want) in [
            ("none", CookieSameSite::None),
            ("lax", CookieSameSite::Lax),
            ("strict", CookieSameSite::Strict),
            ("unspecified", CookieSameSite::Unspecified),
        ] {
            let c = with(&cookie(), "same_site", json!(word));
            let p = parse(&file(json!([c]), json!([]), json!([])), NOW).unwrap();
            assert_eq!(p.cookies[0].same_site, want);
        }
        assert_eq!(
            reason(with(&cookie(), "same_site", json!("Lax"))),
            "bad-same-site"
        );
    }

    #[test]
    fn same_site_none_without_secure_becomes_the_engines_default() {
        let c = with(
            &with(&cookie(), "same_site", json!("none")),
            "secure",
            json!(false),
        );
        let p = parse(&file(json!([c]), json!([]), json!([])), NOW).unwrap();
        assert_eq!(p.cookies[0].same_site, CookieSameSite::Unspecified);
        let c = with(&cookie(), "same_site", json!("none"));
        let p = parse(&file(json!([c]), json!([]), json!([])), NOW).unwrap();
        assert_eq!(p.cookies[0].same_site, CookieSameSite::None);
    }

    #[test]
    fn a_cookie_with_a_bad_host_name_value_path_or_size_is_skipped_by_reason() {
        for host in [
            "",
            ".",
            "..a.com",
            "a..com",
            "a b.com",
            "exa/mple.com",
            "bücher.de",
            "a.com\n",
        ] {
            assert_eq!(
                reason(with(&cookie(), "host", json!(host))),
                "bad-host",
                "{host:?}"
            );
        }
        // Not a bad host: one dot, a plain name, an address, an underscore.
        for host in [
            ".example.com",
            "example.com",
            "localhost",
            "127.0.0.1",
            "_dmarc.example.com",
        ] {
            let c = with(&cookie(), "host", json!(host));
            let p = parse(&file(json!([c]), json!([]), json!([])), NOW).unwrap();
            assert_eq!(p.cookies.len(), 1, "{host}");
        }
        for name in ["", "a b", "a=b", "a;b", "a\tb", "a\u{7f}", "a,b"] {
            assert_eq!(
                reason(with(&cookie(), "name", json!(name))),
                "bad-name",
                "{name:?}"
            );
        }
        for value in ["a;b", "a\nb", "a\u{0}b", "a\u{85}b"] {
            assert_eq!(
                reason(with(&cookie(), "value", json!(value))),
                "bad-value",
                "{value:?}"
            );
        }
        for path in ["", "x", "/a;b", "/a\nb"] {
            assert_eq!(
                reason(with(&cookie(), "path", json!(path))),
                "bad-path",
                "{path:?}"
            );
        }
        assert_eq!(
            reason(with(&cookie(), "name", json!("n".repeat(NAME_MAX + 1)))),
            "too-long"
        );
        assert_eq!(
            reason(with(&cookie(), "value", json!("v".repeat(PAIR_MAX)))),
            "too-long"
        );
        assert_eq!(
            reason(with(
                &cookie(),
                "path",
                json!(format!("/{}", "p".repeat(PATH_MAX)))
            )),
            "too-long"
        );
        assert_eq!(
            reason(with(
                &cookie(),
                "host",
                json!(format!("{}.com", "h".repeat(HOST_MAX)))
            )),
            "bad-host"
        );
    }

    #[test]
    fn a_cookie_missing_a_field_or_with_a_field_of_the_wrong_kind_is_malformed() {
        for key in [
            "host",
            "name",
            "value",
            "path",
            "secure",
            "http_only",
            "same_site",
            "expires",
        ] {
            let mut c = cookie();
            c.as_object_mut().unwrap().remove(key);
            assert_eq!(reason(c), "malformed", "missing {key}");
        }
        for (key, v) in [
            ("secure", json!("yes")),
            ("http_only", json!(1)),
            ("host", json!(5)),
            ("expires", json!("soon")),
        ] {
            assert_eq!(reason(with(&cookie(), key, v)), "malformed", "{key}");
        }
        assert_eq!(reason(json!("a cookie")), "malformed");
        assert_eq!(reason(json!(null)), "malformed");
        assert_eq!(
            reason(with(&cookie(), "expires", json!(1e300))),
            "bad-expiry"
        );
    }

    #[test]
    fn two_cookies_of_one_key_are_one_and_the_later_wins() {
        let a = cookie();
        let b = with(&cookie(), "value", json!("later"));
        let other = with(&cookie(), "path", json!("/x"));
        let p = parse(&file(json!([a, b, other]), json!([]), json!([])), NOW).unwrap();
        assert_eq!(p.cookies.len(), 2);
        assert_eq!(p.cookies[0].value, "later");
        assert_eq!(p.skipped.cookies.get("duplicate"), Some(&1));
        assert_eq!(p.cookies_in_file, 3);
        // A host in another case is the same key.
        let upper = with(&cookie(), "host", json!(".EXAMPLE.com"));
        let p = parse(&file(json!([cookie(), upper]), json!([]), json!([])), NOW).unwrap();
        assert_eq!(p.cookies.len(), 1);
    }

    #[test]
    fn the_cookies_are_counted_per_site() {
        let c = |host: &str, name: &str| {
            with(&with(&cookie(), "host", json!(host)), "name", json!(name))
        };
        let p = parse(
            &file(
                json!([
                    c(".a.com", "x"),
                    c("a.com", "y"),
                    c(".a.com", "z"),
                    c(".b.org", "x")
                ]),
                json!([]),
                json!([]),
            ),
            NOW,
        )
        .unwrap();
        let sites = p.cookie_sites();
        assert_eq!(sites.get("a.com"), Some(&3));
        assert_eq!(sites.get("b.org"), Some(&1));
    }

    fn visit(url: &str, visits: impl Into<Value>, last: impl Into<Value>) -> Value {
        json!({"url": url, "title": "T", "visits": visits.into(), "last_visit": last.into()})
    }

    fn history_skips(rows: Value) -> BTreeMap<&'static str, usize> {
        parse(&file(json!([]), rows, json!([])), NOW)
            .unwrap()
            .skipped
            .history
    }

    #[test]
    fn a_history_row_keeps_its_count_and_time() {
        let t = (NOW - 5000) * 1000;
        let p = parse(
            &file(
                json!([]),
                json!([visit("https://a.example/p?q=1", json!(7), json!(t))]),
                json!([]),
            ),
            NOW,
        )
        .unwrap();
        assert_eq!(p.visits.len(), 1);
        assert_eq!(p.visits[0].url, "https://a.example/p?q=1");
        assert_eq!((p.visits[0].visits, p.visits[0].last_visit), (7, t));
        assert_eq!(p.visits[0].title, "T");
    }

    #[test]
    fn a_history_row_that_is_not_a_web_page_or_has_no_count_or_time_is_skipped_by_reason() {
        let t = NOW * 1000 - 1;
        let s = history_skips(json!([
            visit("file:///C:/x", json!(1), t),
            visit("javascript:alert(1)", json!(1), t),
            visit("about:blank", json!(1), t),
            visit("ftp://a.example/", json!(1), t),
            visit("https://a.example/ b", json!(1), t),
            visit("https://a.example/\n", json!(1), t),
            visit(
                &format!("https://a.example/{}", "x".repeat(URL_MAX)),
                json!(1),
                t
            ),
            visit("https://a.example/", json!(0), t),
            visit("https://a.example/", json!(-3), t),
            visit("https://a.example/", json!("many"), t),
            visit("https://a.example/", json!(1), json!(0)),
            visit("https://a.example/", json!(1), json!(-5)),
            json!({"title": "no url"}),
            json!(7),
        ]));
        assert_eq!(s.get("not-web"), Some(&4));
        assert_eq!(s.get("malformed"), Some(&4), "{s:?}");
        assert_eq!(s.get("too-long"), Some(&1));
        assert_eq!(s.get("bad-count"), Some(&3));
        assert_eq!(s.get("bad-time"), Some(&2));
    }

    #[test]
    fn a_history_time_in_the_future_is_held_at_now_and_a_title_is_cleaned_and_cut() {
        let far = json!((NOW + 100 * 86_400) * 1000);
        let mut row = visit("https://a.example/", json!(2), far);
        row["title"] = json!(format!("a\u{0}b\n{}", "t".repeat(TITLE_MAX + 50)));
        let p = parse(&file(json!([]), json!([row]), json!([])), NOW).unwrap();
        assert_eq!(p.visits[0].last_visit, NOW * 1000);
        assert!(p.visits[0].title.starts_with("a b "));
        assert_eq!(p.visits[0].title.chars().count(), TITLE_MAX);
        assert!(!p.visits[0].title.chars().any(char::is_control));
    }

    #[test]
    fn history_rows_of_one_address_are_merged_into_one() {
        let t = (NOW - 100) * 1000;
        let p = parse(
            &file(
                json!([]),
                json!([
                    visit("https://a.example/", json!(2), json!(t)),
                    visit("https://a.example/", json!(3), json!(t + 5)),
                    visit("https://b.example/", json!(1), json!(t)),
                ]),
                json!([]),
            ),
            NOW,
        )
        .unwrap();
        assert_eq!(p.visits.len(), 2);
        assert_eq!((p.visits[0].visits, p.visits[0].last_visit), (5, t + 5));
        assert_eq!(p.skipped.history.get("duplicate"), Some(&1));
        assert_eq!(p.history_in_file, 3);
    }

    fn bookmark(url: &str, folder: &str) -> Value {
        json!({"url": url, "title": "B", "folder": folder})
    }

    #[test]
    fn a_bookmark_keeps_its_folder_and_a_bad_one_is_skipped_by_reason() {
        let p = parse(
            &file(
                json!([]),
                json!([]),
                json!([
                    bookmark("https://a.example/", ""),
                    bookmark("https://b.example/", "News"),
                    bookmark("https://a.example/", "News"),
                    bookmark("javascript:alert(1)", ""),
                    bookmark("place:folder=5", ""),
                    bookmark("https://c.example/ x", ""),
                    json!({"title": "no url"}),
                ]),
            ),
            NOW,
        )
        .unwrap();
        assert_eq!(p.bookmarks.len(), 2);
        assert_eq!(p.bookmarks[1].folder, "News");
        assert_eq!(p.skipped.bookmarks.get("duplicate"), Some(&1));
        assert_eq!(p.skipped.bookmarks.get("not-web"), Some(&2));
        assert_eq!(p.skipped.bookmarks.get("malformed"), Some(&2));
        assert_eq!(p.bookmarks_in_file, 7);
    }

    #[test]
    fn a_file_with_the_wrong_version_source_or_shape_is_refused_whole() {
        let bad = |v: Value| parse(v.to_string().as_bytes(), NOW).unwrap_err();
        assert_eq!(parse(b"not json", NOW).unwrap_err(), Reject::NotJson);
        assert_eq!(parse(b"", NOW).unwrap_err(), Reject::NotJson);
        assert_eq!(
            parse(&[0xff, 0xfe, 0x00], NOW).unwrap_err(),
            Reject::NotJson
        );
        assert_eq!(bad(json!([1, 2])), Reject::Shape);
        assert_eq!(bad(json!({"source": "zen"})), Reject::Version);
        assert_eq!(bad(json!({"version": 2, "source": "zen"})), Reject::Version);
        assert_eq!(
            bad(json!({"version": "1", "source": "zen"})),
            Reject::Version
        );
        assert_eq!(bad(json!({"version": 1})), Reject::Source);
        assert_eq!(bad(json!({"version": 1, "source": "edge"})), Reject::Source);
        assert_eq!(
            bad(json!({"version": 1, "source": "zen", "cookies": "many"})),
            Reject::Shape
        );
        assert_eq!(
            bad(json!({"version": 1, "source": "chrome", "history": {"a": 1}})),
            Reject::Shape
        );
        // A missing list is an empty one.
        let p = parse(br#"{"version":1,"source":"chrome"}"#, NOW).unwrap();
        assert_eq!(p.source, Source::Chrome);
        assert!(p.cookies.is_empty() && p.visits.is_empty() && p.bookmarks.is_empty());
    }

    #[test]
    fn a_list_over_its_limit_is_refused_whole_not_cut() {
        let many = |n: usize| Value::Array(vec![json!(null); n]);
        let file = |key: &str, n: usize| {
            json!({"version": 1, "source": "zen", key: many(n)})
                .to_string()
                .into_bytes()
        };
        assert_eq!(
            parse(&file("cookies", COOKIES_MAX + 1), NOW).unwrap_err(),
            Reject::TooMany("cookies")
        );
        assert_eq!(
            parse(&file("history", HISTORY_MAX + 1), NOW).unwrap_err(),
            Reject::TooMany("history")
        );
        assert_eq!(
            parse(&file("bookmarks", BOOKMARKS_MAX + 1), NOW).unwrap_err(),
            Reject::TooMany("bookmarks")
        );
        // At the limit it is read (every record malformed here, and counted).
        let p = parse(&file("bookmarks", BOOKMARKS_MAX), NOW).unwrap();
        assert_eq!(p.skipped.bookmarks.get("malformed"), Some(&BOOKMARKS_MAX));
        assert_eq!(Reject::TooMany("history").word(), "too-many-history");
    }

    #[test]
    fn the_report_holds_counts_and_sites_and_no_value_address_title_or_name() {
        let secret = with(&cookie(), "value", json!("TOPSECRETVALUE"));
        let secret = with(&secret, "name", json!("SECRETNAME"));
        let p = parse(
            &file(
                json!([secret, with(&cookie(), "host", json!("bad host"))]),
                json!([visit("https://private.example/SECRETPATH", json!(3), json!((NOW - 9) * 1000))]),
                json!([json!({"url": "https://marks.example/SECRETMARK", "title": "SECRETTITLE", "folder": "SECRETFOLDER"})]),
            ),
            NOW,
        )
        .unwrap();
        let o = Outcome {
            file_deleted: true,
            cookies_applied: Some(1),
            cookies_refused: Some(0),
            history_written: Some(1),
            bookmarks: Some(fb_store::BookmarkImport {
                added: 1,
                folders_added: 1,
                ..Default::default()
            }),
            engine_ended: Some(true),
            ..Default::default()
        };
        let text = report(Some(&p), None, &o).to_string();
        for secret in [
            "TOPSECRET",
            "SECRETNAME",
            "SECRETPATH",
            "SECRETMARK",
            "SECRETTITLE",
            "SECRETFOLDER",
            "private.example",
            "marks.example",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let r: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(r["mode"], "import");
        assert_eq!(r["source"], "zen");
        assert_eq!(r["file_deleted"], true);
        assert_eq!(r["cookies"]["in_file"], 2);
        assert_eq!(r["cookies"]["valid"], 1);
        assert_eq!(r["cookies"]["applied"], 1);
        assert_eq!(r["cookies"]["sites"]["example.com"], 1);
        assert_eq!(r["history"]["addresses"], 1);
        assert_eq!(r["bookmarks"]["added"], 1);
        assert_eq!(r["bookmarks"]["folders_made"], 1);
        assert_eq!(r["skipped"]["cookies"]["bad-host"], 1);
    }

    #[test]
    fn cookies_are_a_success_only_when_all_went_in_and_the_engine_was_seen_to_end() {
        let p = parse(&file(json!([cookie()]), json!([]), json!([])), NOW).unwrap();
        for (refused, ended, error) in [
            (0, Some(true), Value::Null),
            (1, Some(true), json!("cookies-refused")),
            (0, Some(false), json!("engine-did-not-end")),
            (0, None, json!("engine-end-unknown")),
            (1, None, json!("engine-end-unknown")),
        ] {
            let mut o = Outcome::default();
            o.cookies_went_in(3, refused, ended);
            let r = report(Some(&p), None, &o);
            assert_eq!(r["error"], error);
            assert_eq!(r["ok"], error.is_null());
            assert_eq!(r["cookies"]["applied"], 3);
            assert_eq!(r["cookies"]["refused"], refused);
            assert_eq!(r["cookies"]["engine_ended"], json!(ended));
        }
        let mut o = Outcome {
            error: Some("store-write-failed"),
            ..Default::default()
        };
        o.cookies_went_in(3, 1, Some(true));
        assert_eq!(o.error, Some("store-write-failed"));
    }

    #[test]
    fn a_dry_run_report_has_no_applied_numbers_and_a_refusal_names_its_word() {
        let p = parse(&file(json!([cookie()]), json!([]), json!([])), NOW).unwrap();
        let o = Outcome {
            dry_run: true,
            ..Default::default()
        };
        let r = report(Some(&p), None, &o);
        assert_eq!(r["mode"], "dry-run");
        assert_eq!(r["ok"], true);
        assert!(r["cookies"]["applied"].is_null());
        assert!(r["bookmarks"]["added"].is_null());
        assert_eq!(r["cookies"]["valid"], 1);
        let r = report(None, Some(Reject::Version), &Outcome::default());
        assert_eq!(r["ok"], false);
        assert_eq!(r["error"], "wrong-version");
        assert!(r.get("cookies").is_none());
    }
}
