//! Zen (Firefox): cookies.sqlite holds cookies in plain text; places.sqlite holds history and bookmarks.

use crate::copyset::{changed, open_copy};
use crate::model::{is_web, Bookmark, Cookie, Export, Stats, Visit};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

pub fn default_root() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("zen")
        .join("Profiles")
}

pub struct Listed {
    pub name: String,
    pub cookies: Option<usize>,
    pub changed: i64,
}

/// The profile folders under `root` that have a cookies.sqlite.
pub fn list(root: &Path) -> Vec<Listed> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return v;
    };
    for e in rd.flatten() {
        let cj = e.path().join("cookies.sqlite");
        if !cj.is_file() {
            continue;
        }
        let cookies = tempfile::tempdir().ok().and_then(|t| {
            // A count without the newest rows would be a wrong one: not readable.
            let (c, None) = open_copy(&cj, t.path()).ok()? else {
                return None;
            };
            c.query_row("SELECT COUNT(*) FROM moz_cookies", [], |r| {
                r.get::<_, i64>(0)
            })
            .ok()
            .map(|n| n as usize)
        });
        v.push(Listed {
            name: e.file_name().to_string_lossy().into_owned(),
            cookies,
            changed: changed(&cj),
        });
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn same_site(n: i64) -> &'static str {
    match n {
        0 => "none",
        1 => "lax",
        2 => "strict",
        _ => "unspecified",
    }
}

pub fn read(profile: &Path) -> Result<(Export, Stats), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut st = Stats::default();
    let mut ex = Export {
        version: 1,
        source: "zen",
        cookies: vec![],
        bookmarks: vec![],
        history: vec![],
    };
    let cj = profile.join("cookies.sqlite");
    if cj.is_file() {
        match open_copy(&cj, tmp.path()) {
            Ok((c, note)) => {
                st.notes.extend(note);
                cookies(&c, &mut ex, &mut st);
            }
            Err(e) => st.notes.push(e),
        }
    } else {
        st.notes.push("no cookies.sqlite in this profile".into());
    }
    let pl = profile.join("places.sqlite");
    if pl.is_file() {
        match open_copy(&pl, tmp.path()) {
            Ok((c, note)) => {
                st.notes.extend(note);
                history(&c, &mut ex);
                bookmarks(&c, &mut ex);
            }
            Err(e) => st.notes.push(e),
        }
    } else {
        st.notes.push("no places.sqlite in this profile".into());
    }
    Ok((ex, st))
}

fn cookies(c: &Connection, ex: &mut Export, st: &mut Stats) {
    let Ok(mut q) = c.prepare(
        "SELECT host, name, value, path, expiry, isSecure, isHttpOnly, sameSite, originAttributes FROM moz_cookies",
    ) else {
        st.notes.push("cookies.sqlite has no moz_cookies table".into());
        return;
    };
    let rows = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)? != 0,
            r.get::<_, i64>(6)? != 0,
            r.get::<_, i64>(7)?,
            r.get::<_, Option<String>>(8)?.unwrap_or_default(),
        ))
    });
    let Ok(rows) = rows else { return };
    for (host, name, value, path, expiry, secure, http_only, ss, origin) in rows.flatten() {
        st.cookie_rows += 1;
        if origin.contains("partitionKey") {
            st.partitioned += 1;
            continue;
        }
        if !origin.is_empty() {
            st.other_context += 1;
            continue;
        }
        // Firefox writes seconds; an old or odd file may hold milliseconds.
        let s = if expiry > 100_000_000_000 {
            expiry / 1000
        } else {
            expiry
        };
        ex.cookies.push(Cookie {
            host,
            name,
            value,
            path,
            expires: if s > 0 { Some(s) } else { None },
            secure,
            http_only,
            same_site: same_site(ss),
        });
    }
}

fn history(c: &Connection, ex: &mut Export) {
    let Ok(mut q) = c.prepare(
        "SELECT url, COALESCE(title, ''), visit_count, last_visit_date FROM moz_places \
         WHERE visit_count > 0 AND last_visit_date IS NOT NULL",
    ) else {
        return;
    };
    let Ok(rows) = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    }) else {
        return;
    };
    for (url, title, n, us) in rows.flatten() {
        if is_web(&url) && n > 0 {
            ex.history.push(Visit {
                url,
                title,
                visits: n as u64,
                last_visit: us / 1000,
            });
        }
    }
}

fn bookmarks(c: &Connection, ex: &mut Export) {
    // type 1 = a bookmark; its parent is a folder (type 2). A parent that is one of the roots (the roots hang off
    // the folder with parent 0 or 1) gives an empty folder name; any other parent gives its title (one level).
    let Ok(mut q) = c.prepare(
        "SELECT p.url, COALESCE(b.title, p.title, ''), COALESCE(f.title, ''), COALESCE(f.parent, 0), f.guid \
         FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk LEFT JOIN moz_bookmarks f ON f.id = b.parent \
         LEFT JOIN moz_bookmarks pf ON pf.id = f.parent \
         WHERE b.type = 1 AND COALESCE(pf.guid, '') <> 'tags________'",
    ) else {
        return;
    };
    let Ok(rows) = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        ))
    }) else {
        return;
    };
    let mut seen = std::collections::HashSet::new();
    for (url, title, folder, fparent, guid) in rows.flatten() {
        if !is_web(&url) {
            continue;
        }
        let root = fparent <= 1 || guid.ends_with("_____") || guid == "root________";
        let folder = if root { String::new() } else { folder };
        if seen.insert((url.clone(), folder.clone())) {
            ex.bookmarks.push(Bookmark { url, title, folder });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(dir: &Path) {
        let c = Connection::open(dir.join("cookies.sqlite")).unwrap();
        c.execute_batch(
            "CREATE TABLE moz_cookies (id INTEGER PRIMARY KEY, originAttributes TEXT NOT NULL DEFAULT '', name TEXT, value TEXT, \
             host TEXT, path TEXT, expiry INTEGER, isSecure INTEGER, isHttpOnly INTEGER, sameSite INTEGER);
             INSERT INTO moz_cookies VALUES (1,'','sid','v1','.example.com','/',1900000000,1,1,1);
             INSERT INTO moz_cookies VALUES (2,'','pref','v2','example.org','/a',1900000000000,0,0,0);
             INSERT INTO moz_cookies VALUES (3,'^partitionKey=%28https%2Cx.com%29','p','v3','.t.com','/',1900000000,1,0,0);
             INSERT INTO moz_cookies VALUES (4,'','sess','v4','s.com','/',0,0,0,2);
             INSERT INTO moz_cookies VALUES (5,'^userContextId=2','sid','v5','.example.com','/',1900000000,1,1,1);",
        )
        .unwrap();
        let p = Connection::open(dir.join("places.sqlite")).unwrap();
        p.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, last_visit_date INTEGER);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, title TEXT, guid TEXT);
             INSERT INTO moz_places VALUES (1,'https://a.com/','A',3,1700000000123000);
             INSERT INTO moz_places VALUES (2,'place:sort=8','Q',1,1700000000000000);
             INSERT INTO moz_places VALUES (3,'https://never.com/','N',0,NULL);
             INSERT INTO moz_places VALUES (4,'https://b.com/','B',1,1700000001000000);
             INSERT INTO moz_places VALUES (5,'file:///c:/x','F',1,1700000001000000);
             INSERT INTO moz_bookmarks VALUES (1,2,NULL,0,'','root________');
             INSERT INTO moz_bookmarks VALUES (2,2,NULL,1,'menu','menu________');
             INSERT INTO moz_bookmarks VALUES (3,2,NULL,2,'Work','abcdefghijkl');
             INSERT INTO moz_bookmarks VALUES (4,1,1,3,'A mark','g1');
             INSERT INTO moz_bookmarks VALUES (5,1,4,2,'B mark','g2');
             INSERT INTO moz_bookmarks VALUES (6,1,5,2,'File','g3');
             INSERT INTO moz_bookmarks VALUES (7,1,2,2,'Query','g4');
             INSERT INTO moz_bookmarks VALUES (8,2,NULL,1,'','tags________');
             INSERT INTO moz_bookmarks VALUES (9,2,NULL,8,'mytag','tagfolder123');
             INSERT INTO moz_bookmarks VALUES (10,1,4,9,'','g5');",
        )
        .unwrap();
    }

    #[test]
    fn reads_cookies_history_and_bookmarks() {
        let d = tempfile::tempdir().unwrap();
        fixture(d.path());
        let (ex, st) = read(d.path()).unwrap();
        assert_eq!(st.cookie_rows, 5);
        assert_eq!(st.partitioned, 1);
        assert_eq!(
            st.other_context, 1,
            "a container's cookie is not the normal one"
        );
        assert_eq!(ex.cookies.len(), 3);
        assert_eq!(ex.cookies[0].expires, Some(1_900_000_000));
        assert_eq!(ex.cookies[0].same_site, "lax");
        assert!(ex.cookies[0].secure && ex.cookies[0].http_only);
        assert_eq!(
            ex.cookies[1].expires,
            Some(1_900_000_000),
            "milliseconds are cut to seconds"
        );
        assert_eq!(
            ex.cookies[2].expires, None,
            "a zero expiry is a session cookie"
        );
        assert_eq!(ex.cookies[2].same_site, "strict");
        let urls: Vec<_> = ex.history.iter().map(|v| v.url.as_str()).collect();
        assert_eq!(urls, ["https://a.com/", "https://b.com/"]);
        assert_eq!(ex.history[0].last_visit, 1_700_000_000_123);
        assert_eq!(ex.history[0].visits, 3);
        assert_eq!(ex.bookmarks.len(), 2);
        assert_eq!(ex.bookmarks[0].folder, "Work");
        assert_eq!(
            ex.bookmarks[1].folder, "",
            "a root folder gives no folder name"
        );
    }

    #[test]
    fn list_counts_cookies_and_leaves_the_original_alone() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("abc.Default");
        std::fs::create_dir(&p).unwrap();
        fixture(&p);
        std::fs::create_dir(root.path().join("empty")).unwrap();
        let before = std::fs::read(p.join("cookies.sqlite")).unwrap();
        let l = list(root.path());
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].name.as_str(), l[0].cookies), ("abc.Default", Some(5)));
        assert_eq!(std::fs::read(p.join("cookies.sqlite")).unwrap(), before);
    }

    #[test]
    fn a_log_that_cannot_be_copied_is_said_in_the_output() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let p = root.path().join("abc.Default");
        std::fs::create_dir(&p).unwrap();
        fixture(&p);
        let held: Vec<_> = ["cookies.sqlite-wal", "places.sqlite-wal"]
            .iter()
            .map(|n| {
                // Nobody else may open it.
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .share_mode(0)
                    .open(p.join(n))
                    .unwrap()
            })
            .collect();
        let (ex, st) = read(&p).unwrap();
        assert_eq!(ex.cookies.len(), 3, "the rest is still read");
        let text = crate::model::counts_text(&ex, &st);
        for n in ["cookies.sqlite-wal", "places.sqlite-wal"] {
            assert!(
                text.contains(&format!("note: could not copy {n} (")),
                "{text}"
            );
        }
        assert_eq!(
            list(root.path())[0].cookies,
            None,
            "no count that may be short"
        );
        drop(held);
        assert!(read(&p).unwrap().1.notes.is_empty());
        assert_eq!(list(root.path())[0].cookies, Some(5));
    }

    #[test]
    fn a_missing_profile_says_so() {
        let d = tempfile::tempdir().unwrap();
        let (ex, st) = read(d.path()).unwrap();
        assert!(ex.cookies.is_empty() && st.notes.len() == 2);
    }
}
