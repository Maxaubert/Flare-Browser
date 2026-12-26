use std::time::Duration;

use super::*;
use crate::backup::tests::{A, B, Place, bookmark, count, names as files, visit};
use crate::{Db, DownloadRow, PermissionRow, Read, Store};

const DAY: &str = "2026-12-24";
const SITE: &str = "https://a.example";

fn download(state: &str) -> Write {
    Write::PutDownload(DownloadRow {
        id: 7,
        url: "https://a.example/secret-file.zip".into(),
        path: "C:/d/secret-file.zip".into(),
        state: state.into(),
        received: 1,
        total: 1,
        started: 3,
        ended: 4,
    })
}

/// Whether the file has `what` anywhere in it, as rows or in its free space.
fn has(file: &Path, what: &str) -> bool {
    let bytes = fs::read(file).unwrap();
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

/// [`has`] for the copy's file.
fn holds(p: &Place, what: &str) -> bool {
    has(&p.root().join(DAY).join(DB), what)
}

/// [`has`] for the live file and its log.
fn live(p: &Place, what: &str) -> bool {
    has(&p.file(DB), what) || has(&p.file("browser.db-wal"), what)
}

fn title(s: &Store, url: &str, title: &str) {
    s.apply(&Write::Title {
        url: url.into(),
        title: title.into(),
    })
    .unwrap();
}

fn zooms(file: &Path) -> Vec<String> {
    let v = read_json(file).unwrap();
    v[ZOOM_KEY]["sites"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

/// SQLite refuses a vacuum inside a step, as it does on a full disk.
#[test]
fn a_clear_whose_file_cannot_shrink_still_reaches_the_copies() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    bookmark(&s);
    p.backup(&s, DAY);
    let day = p.root().join(DAY);
    s.hold_open(|s| {
        s.apply_first(&Write::ClearHistory).unwrap();
        assert!(s.unshrunk(), "the vacuum ran: the test proves nothing");
    });
    while s.forget_step() {}
    assert!(s.unshrunk(), "that waits for a quiet moment");
    s.shrink_left();
    assert!(!s.unshrunk(), "tried again");
    assert_eq!(count(&p.file(DB), "urls"), 0);
    assert_eq!(count(&day.join(DB), "urls"), 0);
    assert_eq!(count(&day.join(DB), "bookmarks"), 1);
    assert_eq!(files(&day), [DB, SETTINGS]);
}

#[test]
fn what_an_ended_run_left_is_done_in_the_next_and_not_in_a_newer_copy() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    visit(&s, B, 2);
    p.backup(&s, "2026-12-22");
    p.backup(&s, "2026-12-23");
    // The live file has the delete, one copy too, and the run ends.
    s.apply_first(&Write::DeleteUrl(A.into())).unwrap();
    // The log of the live file, then one copy.
    assert!(s.forget_step());
    assert!(s.forget_step());
    drop(s);
    assert!(p.root().join(OWED).exists());
    let left = |day: &str| count(&p.root().join(day).join(DB), "urls");
    assert_eq!(left("2026-12-22") + left("2026-12-23"), 3);

    let s = p.open();
    visit(&s, A, 9);
    p.backup(&s, DAY);
    while s.forget_step() {}
    assert_eq!((left("2026-12-22"), left("2026-12-23")), (1, 1));
    assert_eq!(left(DAY), 2, "a visit made since stays");
    assert_eq!(count(&p.file(DB), "urls"), 2);
    assert!(!p.root().join(OWED).exists());
}

/// The rows went in the last run, and it ended before the file was written anew.
#[test]
fn a_copy_begun_by_an_ended_run_is_written_anew() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, DAY);
    let db = p.root().join(DAY).join(DB);
    let gone = Write::DeleteUrl(A.into());
    // The new file cannot be made: a folder has its name.
    let tmp = db.with_extension(TMP);
    fs::create_dir(&tmp).unwrap();
    s.apply(&gone).unwrap();
    assert_eq!(count(&db, "urls"), 0);
    assert!(holds(&p, "a.example/one"), "the test proves nothing");
    assert!(p.root().join(OWED).exists());
    drop(s);
    fs::remove_dir(&tmp).unwrap();
    let s = p.open();
    while s.forget_step() {}
    assert!(!holds(&p, "a.example/one"));
    assert!(!p.root().join(OWED).exists());
}

#[test]
fn a_copy_kept_apart_after_damage_still_gets_what_it_owes() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, DAY);
    s.apply_first(&Write::DeleteUrl(A.into())).unwrap();
    drop(s);
    fs::write(p.file(DB), "not a database at all".repeat(100)).unwrap();
    let s = p.open();
    while s.forget_step() {}
    let kept = p.root().join(damaged_name(DAY));
    assert_eq!(count(&kept.join(DB), "urls"), 0);
}

#[test]
fn every_delete_comes_back_from_the_file_as_it_was() {
    for w in [
        Write::DeleteUrl(A.into()),
        Write::DeleteRange { from: -1, to: 7 },
        Write::DeleteSite(vec![SITE.into(), "http://a.example".into()]),
        Write::ClearHistory,
        Write::RemoveDownload(7),
        Write::ClearDownloads {
            from: 0,
            to: i64::MAX,
        },
        Write::RemovePermission {
            origin: SITE.into(),
            kind: "camera".into(),
        },
    ] {
        assert_eq!(from_value(&to_value(&w).unwrap()), Some(w));
    }
    assert!(to_value(&Write::RemoveBookmark(1)).is_none());
    assert!(from_value(&json!({ "other": 1 })).is_none());
}

/// A quit waits for no copy past its time: the next run goes on with them.
#[test]
fn a_close_with_no_time_left_leaves_the_copies_to_the_next_run() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, "2026-12-23");
    p.backup(&s, DAY);
    s.apply_first(&Write::DeleteUrl(A.into())).unwrap();
    s.close(Duration::ZERO);
    assert!(p.root().join(OWED).exists());
    assert_eq!(count(&p.root().join(DAY).join(DB), "urls"), 1);
    // The live file is done.
    assert!(!has(&p.file(DB), "a.example"));
    assert!(!p.file("browser.db-wal").exists());

    let s = p.open();
    while s.forget_step() {}
    assert!(!p.root().join(OWED).exists());
    for day in ["2026-12-23", DAY] {
        assert_eq!(count(&p.root().join(day).join(DB), "urls"), 0);
    }
}

/// The store's thread: a job sent behind a delete is not held up by the copies, and a close goes on with them.
#[test]
fn the_copies_wait_for_the_jobs() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, DAY);
    drop(s);
    let db = Db::open(p.file(DB));
    let (seen, was) = std::sync::mpsc::channel();
    let owed = p.root().join(OWED);
    db.write(Write::DeleteUrl(A.into()));
    // Both are sent before the thread has opened the file, so it never runs dry between them.
    db.read(
        Read::Bookmarks,
        Box::new(move |_| seen.send(owed.exists()).unwrap()),
    );
    assert!(was.recv().unwrap(), "the read came before the copies");
    let t = std::time::Instant::now();
    while p.root().join(OWED).exists() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    db.close();
    assert!(!p.root().join(OWED).exists());
    assert_eq!(count(&p.root().join(DAY).join(DB), "urls"), 0);
}

#[test]
fn a_download_under_way_at_the_copy_goes_with_the_list() {
    let p = Place::new();
    let s = p.open();
    s.apply(&download("running")).unwrap();
    p.backup(&s, DAY);
    s.apply(&download("done")).unwrap();
    s.apply(&Write::ClearDownloads { from: 0, to: 10 }).unwrap();
    assert_eq!(count(&p.root().join(DAY).join(DB), "downloads"), 0);
}

#[test]
fn nothing_deleted_is_left_in_the_copy_s_free_space() {
    let p = Place::new();
    let s = p.open();
    let page = |site: &str, n: i64| format!("https://{site}.example/page-{n}");
    for n in 0..300 {
        visit(&s, &page("alone", n), 1000 + n);
        visit(&s, &page("site", n), 5000 + n);
        visit(&s, &page("range", n), 9000 + n);
    }
    s.apply(&download("done")).unwrap();
    s.apply(&Write::PutPermission(PermissionRow {
        origin: "https://asked.example".into(),
        kind: "camera".into(),
        allow: true,
    }))
    .unwrap();
    p.backup(&s, DAY);
    for (what, w) in [
        ("alone.example/page-7", Write::DeleteUrl(page("alone", 7))),
        (
            "site.example",
            Write::DeleteSite(vec!["https://site.example".into()]),
        ),
        (
            "range.example",
            Write::DeleteRange {
                from: 9000,
                to: 9999,
            },
        ),
        ("secret-file", Write::RemoveDownload(7)),
        (
            "asked.example",
            Write::RemovePermission {
                origin: "https://asked.example".into(),
                kind: "camera".into(),
            },
        ),
    ] {
        // The other addresses that start with the same page number stay.
        if what.ends_with("page-7") {
            for n in 70..80 {
                s.apply(&Write::DeleteUrl(page("alone", n))).unwrap();
            }
        }
        assert!(holds(&p, what), "{what} was never in the copy");
        s.apply(&w).unwrap();
        assert!(!holds(&p, what), "{what}");
    }
    assert!(holds(&p, "alone.example/page-8"));
}

/// The live file and its log, read as bytes: neither the addresses and titles nor the older titles stay, also not where
/// rows were moved as the tables grew.
#[test]
fn nothing_deleted_is_left_in_the_live_file_or_its_log() {
    let p = Place::new();
    let s = p.open();
    let pages: Vec<String> = (0..4000)
        // Not in order: the pages of the tables are split again and again.
        .map(|i| (i * 1999) % 4000)
        .map(|n| {
            format!(
                "https://{:05}.example/{}",
                n,
                if n % 5 == 0 { "gone" } else { "kept" }
            )
        })
        .collect();
    for (i, url) in pages.iter().enumerate() {
        let name = url.rsplit('/').next().unwrap();
        s.apply_first(&Write::Visit {
            url: url.clone(),
            title: format!("{name} title"),
            time: i as i64,
        })
        .unwrap();
        if i % 3 == 0 {
            title(&s, url, &format!("{name} title, much longer than before"));
        }
    }
    p.backup(&s, DAY);
    assert!(live(&p, "gone") && holds(&p, "gone"));
    for url in pages.iter().filter(|u| u.ends_with("gone")) {
        s.apply_first(&Write::DeleteUrl(url.clone())).unwrap();
    }
    assert!(
        has(&p.file("browser.db-wal"), "gone"),
        "the test proves nothing"
    );
    assert!(s.forget_step());
    assert!(!live(&p, "gone"), "gone before any copy is looked at");
    while s.forget_step() {}
    assert!(!holds(&p, "gone"));
    assert!(live(&p, "kept title") && holds(&p, "kept title"));

    let site = "https://site.example";
    visit(&s, &format!("{site}/a"), 90_001);
    visit(&s, "https://range.example/a", 90_002);
    bookmark(&s);
    s.apply(&download("done")).unwrap();
    s.apply(&Write::PutPermission(PermissionRow {
        origin: "https://asked.example".into(),
        kind: "camera".into(),
        allow: true,
    }))
    .unwrap();
    for (what, w) in [
        ("site.example", Write::DeleteSite(vec![site.into()])),
        (
            "range.example",
            Write::DeleteRange {
                from: 90_002,
                to: 90_003,
            },
        ),
        ("secret-file", Write::RemoveDownload(7)),
        (
            "asked.example",
            Write::RemovePermission {
                origin: "https://asked.example".into(),
                kind: "camera".into(),
            },
        ),
        ("a.example/one", Write::RemoveBookmark(1)),
        ("kept", Write::ClearHistory),
    ] {
        assert!(live(&p, what), "{what} was never there");
        s.apply(&w).unwrap();
        assert!(!live(&p, what), "{what}");
    }
}

/// A file as an older version leaves it: with rows it deleted still in its free space.
fn older_file(p: &Place) {
    drop(p.open());
    let conn = Connection::open(p.file(DB)).unwrap();
    conn.execute_batch("PRAGMA secure_delete = OFF; PRAGMA application_id = 0;")
        .unwrap();
    history::add_lower(&conn).unwrap();
    for i in 0..200 {
        history::record_visit(&conn, &format!("https://old.example/{i}"), "t", i).unwrap();
    }
    history::record_visit(&conn, B, "t", 900).unwrap();
    history::delete_range(&conn, 0, 200).unwrap();
}

#[test]
fn a_file_of_an_older_version_is_written_anew_once() {
    let p = Place::new();
    older_file(&p);
    assert!(has(&p.file(DB), "old.example"), "the test proves nothing");
    let s = p.open();
    assert!(s.unshrunk());
    s.shrink_left();
    assert!(!live(&p, "old.example") && live(&p, "b.example"));
    drop(s);
    let s = p.open();
    assert!(!s.unshrunk(), "once");
    assert_eq!(count(&p.file(DB), "urls"), 1);
    // A copy put back by hand is as clean.
    p.backup(&s, DAY);
    drop(s);
    fs::copy(p.root().join(DAY).join(DB), p.file(DB)).unwrap();
    assert!(!p.open().unshrunk());
}

/// By itself, on the store's thread, when no job comes.
#[test]
fn a_quiet_store_writes_an_older_file_anew() {
    let p = Place::new();
    older_file(&p);
    let db = Db::open(p.file(DB));
    let t = std::time::Instant::now();
    while has(&p.file(DB), "old.example") && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!has(&p.file(DB), "old.example"));
    db.write(Write::DeleteUrl(B.into()));
    db.close();
    assert_eq!(db.failed_writes(), 0);
    assert_eq!(count(&p.file(DB), "urls"), 0);
}

#[test]
fn only_a_full_disk_lets_a_copy_wait() {
    let of = |code| rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None);
    assert!(no_room(&of(rusqlite::ffi::SQLITE_FULL)));
    assert!(!no_room(&of(rusqlite::ffi::SQLITE_CORRUPT)));
    assert!(!no_room(&of(rusqlite::ffi::SQLITE_IOERR)));
}

/// The rest of the copy does not wait with its database, and nothing waits that the next run would not know of.
#[test]
fn a_full_disk_holds_up_only_the_copy_s_database() {
    let full = |_: &Path, _: &[&Write]| -> rusqlite::Result<bool> {
        Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            None,
        ))
    };
    let site = Write::DeleteSite(vec![SITE.into()]);
    for w in [Write::ClearHistory, site] {
        for noted in [true, false] {
            let p = Place::new();
            let s = p.open();
            visit(&s, A, 1);
            fs::write(p.file(SESSION), format!(r#"{{"tabs":["{A}"]}}"#)).unwrap();
            p.backup(&s, DAY);
            let day = p.root().join(DAY);
            assert!(day.join(SESSION).exists(), "the test proves nothing");
            assert_eq!(forget_copy(&day, &[&w], false, noted, full), !noted);
            assert!(!day.join(SESSION).exists(), "{w:?}");
            assert_eq!(day.join(DB).exists(), noted, "{w:?}");
        }
    }
}

/// A folder in the way of `owed.json` stands for the full disk.
#[test]
fn a_debt_that_could_not_be_written_down_is_known() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, DAY);
    let mut owed = Owed::load(p.root());
    let file = p.root().join(OWED);
    fs::create_dir(&file).unwrap();
    owed.add(&Write::ClearHistory);
    assert!(!owed.noted);
    fs::remove_dir(&file).unwrap();
    owed.add(&Write::ClearHistory);
    assert!(owed.noted);
}

#[test]
fn an_origin_is_named_only_whole() {
    let site = "http://localhost";
    for (text, named) in [
        (r#"{"url":"http://localhost/a"}"#, true),
        (r#"{"http://localhost":125}"#, true),
        ("http://localhost", true),
        ("see http://localhost.", true),
        (r"http://localhost\/a", true),
        ("http://localhost:3000/", false),
        ("http://localhost.example/", false),
        ("http://localhost-a.example/", false),
        ("http://localhosts/", false),
        ("http://localhost:3000/ http://localhost?a", true),
        ("", false),
    ] {
        assert_eq!(names(text, site), named, "{text}");
    }
    assert!(!names("anything", ""));
}

#[test]
fn forgetting_a_site_keeps_the_files_that_name_only_its_neighbour() {
    let p = Place::new();
    fs::write(
        p.file(SESSION),
        r#"{"tabs":[{"url":"https://a.example.org/"},{"url":"https://a.example:8443/"}]}"#,
    )
    .unwrap();
    let s = p.open();
    p.backup(&s, DAY);
    s.apply(&Write::DeleteSite(vec![SITE.into()])).unwrap();
    assert_eq!(files(&p.root().join(DAY)), [DB, SESSION, SETTINGS]);
}

#[test]
fn a_zoom_goes_with_the_last_of_its_site_in_the_copy() {
    let p = Place::new();
    fs::write(
        p.file(SETTINGS),
        r#"{"theme":"dark","page_zoom":{"default":110,"sites":{
            "https://a.example":125,"https://b.example":150,"http://b.example:8080":90,"https://c.example":80}}}"#,
    )
    .unwrap();
    let s = p.open();
    // `a` is bookmarked, `b` and `c` are only visited.
    bookmark(&s);
    visit(&s, A, 1);
    visit(&s, "https://www.b.example/two", 2);
    visit(&s, "https://c.example/", 3);
    p.backup(&s, DAY);
    let day = p.root().join(DAY);
    let file = day.join(SETTINGS);
    s.apply(&Write::DeleteUrl("https://c.example/".into()))
        .unwrap();
    assert_eq!(
        zooms(&file),
        [SITE, "https://b.example", "http://b.example:8080"]
    );
    s.apply(&Write::DeleteRange { from: 2, to: 3 }).unwrap();
    assert_eq!(zooms(&file), [SITE]);
    s.apply(&Write::ClearHistory).unwrap();
    assert_eq!(zooms(&file), [SITE]);
    // Forgotten by name: the bookmark does not keep it, and the rest of the settings stays.
    s.apply(&Write::DeleteSite(vec![SITE.into()])).unwrap();
    let v = read_json(&file).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v[ZOOM_KEY], json!({ "default": 110, "sites": {} }));
    assert_eq!(files(&day), [DB, SETTINGS], "no half-written file is left");
}

#[test]
fn a_settings_copy_that_cannot_be_read_goes_with_the_history() {
    let p = Place::new();
    fs::write(p.file(SETTINGS), "{ not json").unwrap();
    let s = p.open();
    p.backup(&s, DAY);
    s.apply(&Write::ClearHistory).unwrap();
    assert_eq!(files(&p.root().join(DAY)), [DB]);
}

/// By hand: `cargo test -p fb-store --release -- --ignored --nocapture the_cost_in`.
#[test]
#[ignore = "a measurement"]
fn the_cost_in_the_live_file() {
    use std::time::Instant;
    let url = |i: i64| format!("https://site{}.example/a/path/of/some/length/{i}", i % 900);
    for rows in [60_000i64, 460_000] {
        let p = Place::new();
        // As an older version left it.
        drop(p.open());
        let conn = Connection::open(p.file(DB)).unwrap();
        history::add_lower(&conn).unwrap();
        history::atomic(&conn, |c| {
            for i in 0..rows {
                history::record_visit(c, &url(i), "A page title of a usual length", i)?;
            }
            Ok(())
        })
        .unwrap();
        conn.pragma_update(None, "application_id", 0).unwrap();
        drop(conn);
        let mb = fs::metadata(p.file(DB)).unwrap().len() >> 20;
        let s = p.open();
        assert!(s.unshrunk());
        let t = Instant::now();
        s.shrink_left();
        println!("{mb} MB, written anew once: {:?}", t.elapsed());
        let timed = |name: &str, w: &[Write]| {
            let t = Instant::now();
            for w in w {
                s.apply_first(w).unwrap();
            }
            let first = t.elapsed();
            while s.forget_step() {}
            println!(
                "{mb} MB, {name} ({}): {first:?}, then {:?}",
                w.len(),
                t.elapsed() - first
            );
        };
        let visits: Vec<Write> = (0..1000)
            .map(|i| Write::Visit {
                url: url(rows + i * 37),
                title: "A new page".into(),
                time: rows + i,
            })
            .collect();
        timed("visits, the first", &visits);
        timed("visits", &visits);
        timed("address, the first", &[Write::DeleteUrl(url(5))]);
        timed("address", &[Write::DeleteUrl(url(105))]);
        let ten: Vec<Write> = (200..210).map(|i| Write::DeleteUrl(url(i))).collect();
        timed("addresses", &ten);
        timed(
            "a time",
            &[Write::DeleteRange {
                from: rows - 2000,
                to: rows,
            }],
        );
        timed(
            "a site",
            &[Write::DeleteSite(vec!["https://site7.example".into()])],
        );
        timed("all", &[Write::ClearHistory]);
    }
}
