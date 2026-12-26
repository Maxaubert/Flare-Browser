use rusqlite::OpenFlags;

use super::*;
use crate::schema::{MIGRATIONS, VERSION, migrate_with, version};
use crate::{Answer, Bookmark, DownloadRow, PermissionRow, Read, Store, Write, history};

pub(crate) const A: &str = "https://a.example/one";
pub(crate) const B: &str = "https://b.example/two";

pub(crate) struct Place {
    pub(crate) dir: tempfile::TempDir,
}

impl Place {
    pub(crate) fn new() -> Self {
        let p = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::write(p.file(SESSION), format!(r#"{{"tabs":[{{"url":"{A}"}}]}}"#)).unwrap();
        fs::write(p.file(SETTINGS), "{}").unwrap();
        p
    }
    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    pub(crate) fn root(&self) -> PathBuf {
        self.file("backups")
    }
    pub(crate) fn open(&self) -> Store {
        Store::open(&self.file(DB)).unwrap()
    }
    pub(crate) fn backup(&self, s: &Store, day: &str) -> bool {
        s.backup(day, &[self.file(SESSION), self.file(SETTINGS)])
            .unwrap()
    }
}

pub(crate) fn visit(s: &Store, url: &str, time: i64) {
    s.apply(&Write::Visit {
        url: url.into(),
        title: "t".into(),
        time,
    })
    .unwrap();
}

pub(crate) fn bookmark(s: &Store) {
    s.apply(&Write::PutBookmark(Bookmark {
        id: 1,
        parent: None,
        folder: false,
        url: A.into(),
        title: "A".into(),
        position: 0,
    }))
    .unwrap();
}

pub(crate) fn count(db: &Path, table: &str) -> i64 {
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// What is in the backups' folder beside the steps to put one back.
fn copies(root: &Path) -> Vec<String> {
    let mut all = names(root);
    all.retain(|n| n != HELP);
    all
}

/// The files of a folder, sorted: a log or a journal left behind shows here.
pub(crate) fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all
}

/// A file as version `at` left it, with one visit.
fn old_file(path: &Path, at: usize) {
    let mut conn = Connection::open(path).unwrap();
    migrate_with(&mut conn, &MIGRATIONS[..at]).unwrap();
    history::record_visit(&conn, A, "t", 5).unwrap();
    history::record_visit(&conn, B, "t", 6).unwrap();
}

#[test]
fn day_name_known_dates() {
    const DAY: i64 = 86_400_000;
    for (days, name) in [
        (0, "1970-01-01"),
        (59, "1970-03-01"),
        (11_016, "2000-02-29"),
        (20_087, "2024-12-30"),
        (20_811, "2026-12-24"),
        (-1, "1969-12-31"),
    ] {
        assert_eq!(day_name(days * DAY), name);
        assert_eq!(day_name(days * DAY + DAY - 1), name);
        assert!(is_day(name));
    }
}

#[test]
fn a_copy_has_the_wal_rows_the_version_and_the_files() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    assert!(fs::metadata(p.file("browser.db-wal")).unwrap().len() > 0);
    assert!(p.backup(&s, "2026-12-24"));
    let day = p.root().join("2026-12-24");
    assert_eq!(copies(&p.root()), ["2026-12-24"]);
    assert_eq!(names(&day), [DB, SESSION, SETTINGS]);
    assert_eq!(count(&day.join(DB), "visits"), 1);
    let copy = Connection::open(day.join(DB)).unwrap();
    assert_eq!(version(&copy), Ok(VERSION));
}

#[test]
fn a_second_backup_the_same_day_does_nothing_and_a_missing_file_is_skipped() {
    let p = Place::new();
    let s = p.open();
    fs::remove_file(p.file(SESSION)).unwrap();
    assert!(p.backup(&s, "2026-12-24"));
    visit(&s, A, 1);
    assert!(!p.backup(&s, "2026-12-24"));
    let day = p.root().join("2026-12-24");
    assert_eq!(names(&day), [DB, SETTINGS]);
    assert_eq!(count(&day.join(DB), "visits"), 0);
    assert!(s.backup("..\\x", &[]).is_err(), "only a day is a name");
}

#[test]
fn a_backup_that_fails_leaves_nothing_and_an_unfinished_one_goes() {
    let p = Place::new();
    let s = p.open();
    let old = p.root().join("2026-12-20.tmp");
    fs::create_dir_all(&old).unwrap();
    // A folder is no file to copy.
    assert!(
        s.backup("2026-12-24", &[p.dir.path().to_path_buf()])
            .is_err()
    );
    assert_eq!(copies(&p.root()), Vec::<String>::new());
    assert!(p.backup(&s, "2026-12-24"), "the next look makes it");
}

#[test]
fn an_older_file_is_copied_before_its_migration() {
    let p = Place::new();
    old_file(&p.file(DB), 1);
    drop(p.open());
    let made = copies(&p.root());
    assert_eq!(made.len(), 1);
    assert!(made[0].starts_with("before-v1-") && before_day(&made[0]).is_some());
    let copy = Connection::open(p.root().join(&made[0]).join(DB)).unwrap();
    assert_eq!(version(&copy), Ok(1));
    assert_eq!(count(&p.file(DB), "visits"), 2);
}

#[test]
fn the_steps_to_put_a_copy_back_are_beside_the_copies() {
    let p = Place::new();
    let s = p.open();
    let help = p.root().join(HELP);
    assert!(p.backup(&s, "2026-12-01") && help.is_file());
    // Lost or changed: the next look writes it again, also when the day has its copy.
    fs::write(&help, "x").unwrap();
    assert!(!p.backup(&s, "2026-12-01"));
    let text = fs::read_to_string(&help).unwrap();
    for (n, says) in [
        "Close every window",
        "folder of the day",
        "Copy its files",
        "profile folder",
        "Delete browser.db-wal and browser.db-shm",
        "Paste",
        "Start the browser",
    ]
    .into_iter()
    .enumerate()
    {
        let step = format!("{}. ", n + 1);
        assert!(
            text.lines()
                .any(|l| l.starts_with(&step) && l.contains(says)),
            "{step}{says}: {text}"
        );
    }
    // The old copies go, it stays.
    for d in 10..=19 {
        p.backup(&s, &format!("2026-12-{d}"));
    }
    assert_eq!(copies(&p.root()).len(), KEEP_DAILY);
    assert!(help.is_file());
}

#[test]
fn a_new_file_makes_no_copy() {
    let p = Place::new();
    drop(p.open());
    drop(p.open());
    assert!(!p.root().exists());
}

#[test]
fn prune_keeps_seven_and_leaves_other_names() {
    let p = Place::new();
    let s = p.open();
    let kept = [
        "2026-12-01 (mine)",
        "damaged-2026-01-01",
        "before-vx-2026-01-01",
    ];
    let old = [
        "before-v3-2026-01-02",
        "before-v1-2026-01-05",
        "before-v2-2026-01-04",
        "before-v9-2026-01-01",
    ];
    for name in kept.iter().chain(&old) {
        fs::create_dir_all(p.root().join(name)).unwrap();
    }
    for d in 10..=19 {
        assert!(p.backup(&s, &format!("2026-12-{d}")));
    }
    let left = copies(&p.root());
    let days: Vec<&String> = left.iter().filter(|n| is_day(n)).collect();
    assert_eq!(days.len(), KEEP_DAILY);
    assert_eq!(days[0], "2026-12-13");
    for name in kept.iter().chain(&old[..3]) {
        assert!(left.iter().any(|n| n == name), "{name} stays in {left:?}");
    }
    assert!(!left.iter().any(|n| n == old[3]), "by day, not by version");
}

#[test]
fn a_deleted_address_leaves_every_copy_and_the_bookmarks_stay() {
    let p = Place::new();
    // The copy from before the migration is of version 1.
    old_file(&p.file(DB), 1);
    let s = p.open();
    bookmark(&s);
    p.backup(&s, "2026-12-23");
    p.backup(&s, "2026-12-24");
    s.apply(&Write::DeleteUrl(A.into())).unwrap();
    let all = copies(&p.root());
    assert_eq!(all.len(), 3);
    for name in &all {
        let db = p.root().join(name).join(DB);
        assert_eq!(count(&db, "urls"), 1, "{name}");
        assert_eq!(count(&db, "visits"), 1, "{name}");
    }
    let day = p.root().join("2026-12-24");
    assert_eq!(count(&day.join(DB), "bookmarks"), 1);
    assert_eq!(names(&day), [DB, SESSION, SETTINGS], "no log is left");
    s.apply(&Write::DeleteRange { from: 6, to: 7 }).unwrap();
    for name in &all {
        assert_eq!(count(&p.root().join(name).join(DB), "visits"), 0, "{name}");
    }
    let before = all.iter().find(|n| n.starts_with("before")).unwrap();
    let copy = Connection::open(p.root().join(before).join(DB)).unwrap();
    assert_eq!(version(&copy), Ok(1), "a copy is never migrated");
}

#[test]
fn a_forgotten_site_leaves_the_copies_with_the_files_that_name_it() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    visit(&s, B, 2);
    s.apply(&Write::PutPermission(PermissionRow {
        origin: "https://a.example".into(),
        kind: "camera".into(),
        allow: true,
    }))
    .unwrap();
    p.backup(&s, "2026-12-24");
    let day = p.root().join("2026-12-24");
    s.apply(&Write::DeleteSite(vec!["https://c.example".into()]))
        .unwrap();
    assert_eq!(names(&day), [DB, SESSION, SETTINGS]);
    s.apply(&Write::DeleteSite(vec!["https://a.example".into()]))
        .unwrap();
    s.apply(&Write::RemovePermission {
        origin: "https://a.example".into(),
        kind: "camera".into(),
    })
    .unwrap();
    assert_eq!(names(&day), [DB, SETTINGS]);
    assert_eq!(count(&day.join(DB), "visits"), 1);
    assert_eq!(count(&day.join(DB), "permissions"), 0);
}

#[test]
fn clear_removes_the_session_copies_and_the_downloads_go_by_their_own_clear() {
    let p = Place::new();
    old_file(&p.file(DB), 1);
    let s = p.open();
    s.apply(&Write::PutDownload(DownloadRow {
        id: 7,
        url: A.into(),
        path: "C:/d/f".into(),
        state: "done".into(),
        received: 1,
        total: 1,
        started: 3,
        ended: 4,
    }))
    .unwrap();
    p.backup(&s, "2026-12-24");
    let day = p.root().join("2026-12-24");
    s.apply(&Write::ClearHistory).unwrap();
    assert_eq!(names(&day), [DB, SETTINGS]);
    assert_eq!(count(&day.join(DB), "urls"), 0);
    assert_eq!(count(&day.join(DB), "downloads"), 1);
    // The version 1 copy has no downloads: it is left whole.
    s.apply(&Write::ClearDownloads { from: 0, to: 10 }).unwrap();
    assert_eq!(count(&day.join(DB), "downloads"), 0);
    for name in copies(&p.root()) {
        assert!(p.root().join(name).join(DB).exists());
    }
}

#[test]
fn a_copy_that_cannot_be_changed_is_removed() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, "2026-12-24");
    let day = p.root().join("2026-12-24");
    fs::write(day.join(DB), "not a database at all".repeat(100)).unwrap();
    s.apply(&Write::DeleteUrl(A.into())).unwrap();
    assert_eq!(names(&day), [SESSION, SETTINGS]);
}

#[test]
fn damage_keeps_the_last_good_copy() {
    let p = Place::new();
    let s = p.open();
    visit(&s, A, 1);
    p.backup(&s, "2026-12-23");
    p.backup(&s, "2026-12-24");
    drop(s);
    fs::write(p.file(DB), "not a database at all".repeat(100)).unwrap();
    let s = p.open();
    assert_eq!(
        s.answer(&Read::Visited { limit: 9 }),
        Answer::Visited(vec![])
    );
    assert_eq!(copies(&p.root()), ["2026-12-23", "damaged-2026-12-24"]);
    for d in 10..=25 {
        p.backup(&s, &format!("2027-01-{d}"));
    }
    let kept = p.root().join("damaged-2026-12-24").join(DB);
    assert_eq!(count(&kept, "visits"), 1);
}

/// The room on the drive while `days` holds more than one copy, and when it holds one or none.
fn full_until(root: &Path, left: usize, then: u64) -> impl Fn() -> Option<u64> {
    move || {
        let days = folders(root).iter().filter(|n| is_day(n)).count();
        Some(if days > left { 1000 } else { then })
    }
}

fn five_days(p: &Place) -> Connection {
    let s = p.open();
    visit(&s, A, 1);
    for d in 10..15 {
        assert!(p.backup(&s, &format!("2026-12-{d}")));
    }
    fs::create_dir_all(p.root().join("before-v3-2026-01-02")).unwrap();
    fs::create_dir_all(p.root().join("damaged-2026-01-01")).unwrap();
    drop(s);
    Connection::open(p.file(DB)).unwrap()
}

#[test]
fn a_nearly_full_disk_takes_no_copy_and_keeps_only_the_newest() {
    let p = Place::new();
    let conn = five_days(&p);
    fs::create_dir_all(p.root().join("2026-12-15.tmp")).unwrap();
    let files = [p.file(SESSION)];
    // One byte short of the reserve and the copy.
    let need = size_of(&conn).unwrap() + fs::metadata(&files[0]).unwrap().len() + RESERVE;
    let short = || Some(need - 1);
    assert!(daily(&conn, &p.root(), "2026-12-24", &files, &short).is_err());
    let left = ["2026-12-14", "before-v3-2026-01-02", "damaged-2026-01-01"];
    assert_eq!(copies(&p.root()), left);
    let none = || Some(RESERVE);
    assert!(before_migration(&conn, &p.root(), 2, "2026-12-24", &none).is_err());
    assert_eq!(copies(&p.root()), left);
    assert_eq!(count(&p.root().join(left[0]).join(DB), "visits"), 1);
    // Just enough, and a drive that does not say.
    assert!(daily(&conn, &p.root(), "2026-12-24", &files, &|| Some(need)).unwrap());
    assert!(daily(&conn, &p.root(), "2026-12-25", &files, &|| None).unwrap());
    assert_eq!(copies(&p.root()).len(), 5);
}

#[test]
fn only_as_many_old_days_go_as_the_new_copy_needs() {
    let p = Place::new();
    let conn = five_days(&p);
    let root = p.root();
    let free = full_until(&root, 3, u64::MAX);
    assert!(daily(&conn, &root, "2026-12-24", &[], &free).unwrap());
    let days: Vec<String> = names(&root).into_iter().filter(|n| is_day(n)).collect();
    assert_eq!(
        days,
        ["2026-12-12", "2026-12-13", "2026-12-14", "2026-12-24"]
    );
}

/// By hand: `cargo test -p fb-store --release -- --ignored --nocapture the_cost`.
#[test]
#[ignore = "a measurement"]
fn the_cost_of_ten_copies() {
    for rows in [60_000i64, 460_000] {
        let p = Place::new();
        let s = p.open();
        let conn = Connection::open(p.file(DB)).unwrap();
        history::add_lower(&conn).unwrap();
        history::atomic(&conn, |c| {
            for i in 0..rows {
                let url = format!("https://site{}.example/a/path/of/some/length/{i}", i % 900);
                history::record_visit(c, &url, "A page title of a usual length", i)?;
            }
            Ok(())
        })
        .unwrap();
        drop(conn);
        let t = std::time::Instant::now();
        p.backup(&s, "2026-12-01");
        let one = t.elapsed();
        let mb = fs::metadata(p.root().join("2026-12-01").join(DB))
            .unwrap()
            .len()
            >> 20;
        for n in 2..=10 {
            let to = p.root().join(format!("damaged-2026-12-{n:02}"));
            fs::create_dir_all(&to).unwrap();
            fs::copy(p.root().join("2026-12-01").join(DB), to.join(DB)).unwrap();
        }
        let timed = |w: Write| {
            let t = std::time::Instant::now();
            let mut owed = crate::forget::Owed::load(p.root());
            owed.add(&w);
            while owed.step() {}
            t.elapsed()
        };
        let url = timed(Write::DeleteUrl(
            "https://site5.example/a/path/of/some/length/5".into(),
        ));
        let range = timed(Write::DeleteRange {
            from: rows - 2000,
            to: rows,
        });
        let site = timed(Write::DeleteSite(vec!["https://site7.example".into()]));
        let clear = timed(Write::ClearHistory);
        println!(
            "{mb} MB: daily {one:?}; ten copies: address {url:?}, range {range:?}, site {site:?}, all {clear:?}"
        );
    }
}
