use super::*;
use crate::backup::tests::{A, B, Place, bookmark, count, names as files, visit};
use crate::{Db, DownloadRow, PermissionRow, Read};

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

/// Whether the copy's file still has `what` anywhere in it, as rows or in its free space.
fn holds(p: &Place, what: &str) -> bool {
    let bytes = fs::read(p.root().join(DAY).join(DB)).unwrap();
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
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

/// The store's thread: a job sent behind a delete is not held up by ten copies, and a close does what is left.
#[test]
fn the_copies_wait_for_the_jobs_and_a_close_does_them() {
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
    db.close();
    assert!(was.recv().unwrap(), "the read came before the copies");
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
