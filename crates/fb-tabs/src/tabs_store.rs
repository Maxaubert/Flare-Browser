//! SessionStore: `session.json` over fb-win's debounced atomic writer (Flare's `tabs_store.rs` pattern).
//!
//! - A save is written on a delay, whole (a temporary file renamed over the real one), so the file is always
//!   the old session or the new one. The quit flushes at once; a crash or a kill leaves the last save.
//! - Nothing is saved before the restore answered: that is the caller's rule, this type only stores what it
//!   is handed.
//! - A file that is too big, not JSON, or JSON of the wrong shape is moved aside as `session.json.bad` before
//!   anything can replace it, and the session starts with one blank tab. When even the move fails, the store
//!   saves nothing for the rest of the run, so the person's file survives.
//! - A file of another layout (older or newer) is copied to `session.json.v<N>` before the first save, so an
//!   upgrade keeps the old file, and going back to an older build never loses what the newer one wrote. Each
//!   such start copies again: the copy is then always the newest of that layout. A copy that cannot be made
//!   stops all saves of the run.
//! - Versions 2 and 3 (rooms) are both this build's. A build from before rooms opens the room in front of a version 3
//!   file, keeps the file as `session.json.v3` and saves version 2 over it. So a version 2 file beside such a copy
//!   means the person is back from an older build: the copy's other rooms come back, once
//!   ([`SessionStore::rooms_back`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fb_win::atomic::{Opened, open_text_capped, set_aside, write_atomic};
use fb_win::debounce::Debounced;

pub use crate::restore::SESSION_FILE_MAX;
use crate::restore::{
    ROOMS_VERSION, SESSION_VERSION, Session, bring_rooms_back, parse_session, session_json,
};

/// How long a save waits for more changes before it is written.
pub const SAVE_DELAY: Duration = Duration::from_millis(400);

pub struct SessionStore {
    file: PathBuf,
    out: Debounced,
    read_only: AtomicBool,
}

impl SessionStore {
    pub fn new(file: impl Into<PathBuf>, delay: Duration) -> Self {
        let file = file.into();
        Self {
            out: Debounced::new(file.clone(), delay),
            file,
            read_only: AtomicBool::new(false),
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The file could not be read nor set aside: saves are dropped for the run.
    pub fn is_read_only(&self) -> bool {
        self.read_only.load(Ordering::SeqCst)
    }

    /// The startup read. A save still inside its delay is the newest state; else the file. A missing file
    /// is an empty session; a broken one is set aside (see the module docs) and also reads as empty.
    pub fn load(&self) -> Session {
        if let Some(p) = self.out.pending()
            && let Ok(l) = parse_session(&p)
        {
            return l.session;
        }
        match open_text_capped(&self.file, SESSION_FILE_MAX) {
            Opened::Missing => Session::default(),
            Opened::Unreadable { moved_aside } => {
                if !moved_aside {
                    self.read_only.store(true, Ordering::SeqCst);
                }
                Session::default()
            }
            Opened::Text(raw) => match parse_session(&raw) {
                Ok(l) => {
                    if ![SESSION_VERSION, ROOMS_VERSION].contains(&l.version) {
                        self.keep_copy(l.version);
                    }
                    let mut session = l.session;
                    if !self.is_read_only() {
                        self.rooms_back(l.version, &mut session);
                    }
                    session
                }
                Err(why) => {
                    if let Opened::Unreadable { moved_aside: false } =
                        set_aside(&self.file, &format!("cannot be used ({why})"))
                    {
                        self.read_only.store(true, Ordering::SeqCst);
                    }
                    Session::default()
                }
            },
        }
    }

    fn beside(&self, end: &str) -> PathBuf {
        let mut name = self.file.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    }

    /// The rooms an older build put aside (module docs) join `s`. The file is written with them before the copy is
    /// deleted, so a run that ends in between loses nothing; a copy beside a file that has rooms is then an old one and
    /// is only deleted, else rooms the person removed would come back. It is not kept: it has the addresses of every
    /// tab, and "Clear browsing data" would not reach it. A damaged one is left alone. When the write fails, `s` has the
    /// rooms all the same: every save of this run then holds them, and with no save the next start merges again.
    fn rooms_back(&self, version: u64, s: &mut Session) {
        let copy = self.beside(&format!(".v{ROOMS_VERSION}"));
        let old = match open_text_capped(&copy, SESSION_FILE_MAX) {
            Opened::Text(raw) => parse_session(&raw),
            Opened::Missing | Opened::Unreadable { .. } => return,
        };
        let Ok(old) = old else { return };
        if version != ROOMS_VERSION {
            let mut merged = s.clone();
            if bring_rooms_back(&mut merged, old.session) {
                *s = merged;
                if let Err(e) = write_atomic(&self.file, &session_json(s)) {
                    log::warn!("the rooms of an older session could not be saved yet: {e}");
                    return;
                }
                log::info!("the rooms an older build put aside are back");
            }
        }
        if let Err(e) = std::fs::remove_file(&copy) {
            log::warn!("{} could not be deleted: {e}", copy.display());
        }
    }

    /// A copy of another layout's file, made before this build writes its own layout over it. An older copy
    /// of that version is replaced: the file read now is the newest the newer build wrote. The copy is made
    /// beside it first and renamed over the old one, so the old copy stays whole until the new one is.
    fn keep_copy(&self, version: u64) {
        let mut name = self.file.as_os_str().to_owned();
        name.push(format!(".v{version}"));
        let copy = PathBuf::from(name);
        let mut part = copy.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let made = std::fs::copy(&self.file, &part).and_then(|_| std::fs::rename(&part, &copy));
        if made.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        match made {
            Ok(_) => log::info!(
                "session.json of version {version} kept as {}",
                copy.display()
            ),
            Err(e) => {
                log::warn!(
                    "session.json of version {version} could not be copied: {e}; not saved this run"
                );
                self.read_only.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn save(&self, s: &Session) {
        if self.is_read_only() {
            return;
        }
        self.out.save(session_json(s));
    }

    /// The quit: a pending save is written now.
    pub fn flush(&self) {
        self.out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restore::SavedTab;
    use std::time::Instant;

    fn one(url: &str) -> Session {
        Session {
            tabs: vec![SavedTab {
                url: url.into(),
                title: "T".into(),
                pinned: false,
                awake: false,
                ..SavedTab::default()
            }],
            ..Session::default()
        }
    }

    fn store(dir: &Path) -> SessionStore {
        SessionStore::new(dir.join("session.json"), Duration::from_secs(60))
    }

    #[test]
    fn no_file_is_an_empty_session() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(store(d.path()).load(), Session::default());
    }

    #[test]
    fn save_flush_and_load_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path());
        s.save(&one("https://a/"));
        // The pending save is the newest state before it is written.
        assert_eq!(s.load(), one("https://a/"));
        s.flush();
        let again = store(d.path());
        assert_eq!(again.load(), one("https://a/"));
        assert!(!d.path().join("session.json.tmp").exists());
    }

    #[test]
    fn a_save_lands_after_the_delay() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let s = SessionStore::new(&f, Duration::from_millis(20));
        s.save(&one("https://a/"));
        s.save(&one("https://b/"));
        let t = Instant::now();
        while !f.exists() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let raw = std::fs::read_to_string(&f).unwrap();
        assert_eq!(parse_session(&raw).unwrap().session, one("https://b/"));
    }

    #[test]
    fn a_broken_file_falls_back_and_is_kept_as_bad() {
        for raw in ["{\"tabs\":", "[1,2,3]", "{\"version\":1,\"tabs\":\"x\"}"] {
            let d = tempfile::tempdir().unwrap();
            let f = d.path().join("session.json");
            std::fs::write(&f, raw).unwrap();
            let s = store(d.path());
            assert_eq!(s.load(), Session::default(), "raw: {raw}");
            assert!(!s.is_read_only());
            assert_eq!(
                std::fs::read_to_string(d.path().join("session.json.bad")).unwrap(),
                raw
            );
            // The first save makes a good file again; the backup stays.
            s.save(&one("https://a/"));
            s.flush();
            assert_eq!(store(d.path()).load(), one("https://a/"));
            assert!(d.path().join("session.json.bad").exists());
        }
    }

    #[test]
    fn an_oversized_file_is_never_read() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let file = std::fs::File::create(&f).unwrap();
        file.set_len(SESSION_FILE_MAX + 1).unwrap();
        drop(file);
        assert_eq!(store(d.path()).load(), Session::default());
        assert!(d.path().join("session.json.bad").exists());
        assert!(!f.exists());
    }

    #[test]
    fn an_old_version_is_migrated_and_saved_new() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        std::fs::write(&f, r#"{"tabs":["https://a/","https://b/"],"active":1}"#).unwrap();
        let s = store(d.path());
        let loaded = s.load();
        assert_eq!(loaded.tabs.len(), 2);
        assert_eq!(loaded.active, 1);
        s.save(&loaded);
        s.flush();
        let raw = std::fs::read_to_string(&f).unwrap();
        assert_eq!(parse_session(&raw).unwrap().version, SESSION_VERSION);
    }

    #[test]
    fn a_newer_version_is_copied_before_it_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let newer = r#"{"version":9,"tabs":["https://a/"],"more":1}"#;
        std::fs::write(&f, newer).unwrap();
        let s = store(d.path());
        assert_eq!(s.load().tabs.len(), 1);
        assert_eq!(
            std::fs::read_to_string(d.path().join("session.json.v9")).unwrap(),
            newer
        );
        s.save(&one("https://b/"));
        s.flush();
        assert_eq!(
            std::fs::read_to_string(d.path().join("session.json.v9")).unwrap(),
            newer
        );
    }

    #[test]
    fn a_second_downgrade_copies_the_newer_file_again() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let v9 = d.path().join("session.json.v9");
        std::fs::write(&v9, r#"{"version":9,"tabs":["https://old/"]}"#).unwrap();
        let newer = r#"{"version":9,"tabs":["https://new/"],"more":2}"#;
        std::fs::write(&f, newer).unwrap();
        let s = store(d.path());
        assert_eq!(s.load().tabs[0].url, "https://new/");
        assert_eq!(std::fs::read_to_string(&v9).unwrap(), newer);
        assert!(!d.path().join("session.json.v9.part").exists());
        assert!(!s.is_read_only());
    }

    #[test]
    fn splits_are_saved_and_a_bad_one_does_not_set_the_file_aside() {
        use crate::split::{Axis, Node, Part, WHOLE};
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let mut session = one("https://a/");
        session.tabs.push(session.tabs[0].clone());
        session.splits = vec![Node::Branch {
            axis: Axis::Row,
            parts: [0, 1]
                .map(|i| Part {
                    size: WHOLE / 2,
                    node: Node::Pane(i),
                })
                .into(),
        }];
        let s = store(d.path());
        s.save(&session);
        s.flush();
        assert_eq!(store(d.path()).load(), session);
        assert!(!d.path().join("session.json.v2").exists());
        std::fs::write(
            &f,
            r#"{"version":1,"tabs":["https://a/"],"splits":{"x":1}}"#,
        )
        .unwrap();
        assert_eq!(store(d.path()).load().tabs.len(), 1);
        assert!(!d.path().join("session.json.bad").exists());
    }

    use crate::restore::SavedRoom;
    use crate::rooms::Label;

    fn room(name: &str, urls: &[&str]) -> SavedRoom {
        let tab = |u: &&str| SavedTab {
            url: (*u).into(),
            ..SavedTab::default()
        };
        SavedRoom {
            label: Label {
                name: name.into(),
                colour: 1,
            },
            front: urls.is_empty(),
            tabs: urls.iter().map(tab).collect(),
            ..SavedRoom::default()
        }
    }

    fn with_rooms() -> Session {
        Session {
            rooms: vec![room("Work", &[]), room("Home", &["https://h/"])],
            ..one("https://a/")
        }
    }

    /// What a build from before rooms does with the file: copies it, then saves its own version 2 with `url` open.
    fn older_build(dir: &Path, url: &str) {
        let f = dir.join("session.json");
        std::fs::copy(&f, dir.join("session.json.v3")).unwrap();
        std::fs::write(&f, session_json(&one(url))).unwrap();
    }

    fn save_to(dir: &Path, s: &Session) {
        let st = store(dir);
        st.save(s);
        st.flush();
    }

    #[test]
    fn rooms_put_aside_by_an_older_build_come_back_once() {
        let d = tempfile::tempdir().unwrap();
        let v3 = d.path().join("session.json.v3");
        save_to(d.path(), &with_rooms());
        assert_eq!(store(d.path()).load(), with_rooms());
        assert!(!v3.exists(), "our own version is not copied");
        older_build(d.path(), "https://new/");
        let back = Session {
            tabs: one("https://new/").tabs,
            ..with_rooms()
        };
        assert_eq!(store(d.path()).load(), back);
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "no copy with the addresses stays: {left:?}");
        // They are in the file already: a run that ends now keeps them.
        assert_eq!(store(d.path()).load(), back);
        // The person removes the rooms: they stay away.
        save_to(d.path(), &one("https://b/"));
        assert_eq!(store(d.path()).load(), one("https://b/"));
        // Away and back a second time.
        save_to(d.path(), &with_rooms());
        older_build(d.path(), "https://two/");
        assert_eq!(store(d.path()).load().rooms, with_rooms().rooms);
        assert!(!v3.exists());
    }

    #[test]
    fn rooms_whose_first_write_fails_are_in_the_run_and_in_its_saves() {
        let d = tempfile::tempdir().unwrap();
        let v3 = d.path().join("session.json.v3");
        save_to(d.path(), &with_rooms());
        older_build(d.path(), "https://new/");
        // A folder where the new file would be written first.
        let tmp = d.path().join("session.json.tmp");
        std::fs::create_dir(&tmp).unwrap();
        let mut s = store(d.path()).load();
        assert_eq!(s.rooms, with_rooms().rooms);
        assert!(v3.exists());
        // Nothing was saved: the next start does the same.
        assert_eq!(store(d.path()).load(), s);
        std::fs::remove_dir(&tmp).unwrap();
        s.rooms.push(room("Third", &["https://t/"]));
        save_to(d.path(), &s);
        assert_eq!(store(d.path()).load(), s);
        assert!(!v3.exists());
        assert_eq!(store(d.path()).load(), s);
    }

    #[test]
    fn a_run_that_ended_before_the_copy_was_deleted_does_not_bring_the_rooms_twice() {
        let d = tempfile::tempdir().unwrap();
        let v3 = d.path().join("session.json.v3");
        save_to(d.path(), &with_rooms());
        std::fs::copy(d.path().join("session.json"), &v3).unwrap();
        assert_eq!(store(d.path()).load(), with_rooms());
        assert!(!v3.exists());
        save_to(d.path(), &one("https://b/"));
        assert!(store(d.path()).load().rooms.is_empty());
    }

    #[test]
    fn the_rooms_of_every_window_come_back_and_a_bad_copy_costs_nothing() {
        use crate::restore::SavedWindow;
        let d = tempfile::tempdir().unwrap();
        let mut s = one("https://a/");
        s.others = vec![SavedWindow {
            tabs: one("https://o/").tabs,
            rooms: with_rooms().rooms,
            ..SavedWindow::default()
        }];
        save_to(d.path(), &s);
        older_build(d.path(), "https://a/");
        let back = store(d.path()).load();
        assert_eq!(back.rooms.len(), 2);
        assert!(back.rooms[0].front);
        assert_eq!(back.rooms[1], with_rooms().rooms[1]);
        // Damage in the copy.
        let d = tempfile::tempdir().unwrap();
        save_to(d.path(), &one("https://a/"));
        std::fs::write(d.path().join("session.json.v3"), "{\"version\":3,").unwrap();
        let st = store(d.path());
        assert_eq!(st.load(), one("https://a/"));
        assert!(!st.is_read_only());
    }

    // Windows-only: the lock is a share_mode(0) handle; Unix has no mandatory locks.
    #[cfg(windows)]
    #[test]
    fn a_locked_file_is_never_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        std::fs::write(&f, r#"{"version":1,"tabs":["https://keep/"]}"#).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&f)
            .unwrap();
        let s = store(d.path());
        assert_eq!(s.load(), Session::default());
        assert!(s.is_read_only());
        s.save(&one("https://lost/"));
        s.flush();
        drop(held);
        assert_eq!(store(d.path()).load().tabs[0].url, "https://keep/");
    }

    #[test]
    fn a_version_1_file_is_copied_before_the_first_version_2_write() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let old = r#"{"version":1,"tabs":["https://a/","https://b/"],"active":1,"closed":[]}"#;
        std::fs::write(&f, old).unwrap();
        let s = store(d.path());
        let loaded = s.load();
        let v1 = d.path().join("session.json.v1");
        assert_eq!(std::fs::read_to_string(&v1).unwrap(), old);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), old, "not written yet");
        s.save(&loaded);
        s.flush();
        assert_eq!(std::fs::read_to_string(&v1).unwrap(), old);
        assert_eq!(store(d.path()).load(), loaded);
    }

    #[test]
    fn with_no_backup_copy_nothing_is_written() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("session.json");
        let old = r#"{"version":1,"tabs":["https://a/"]}"#;
        std::fs::write(&f, old).unwrap();
        // A folder where the copy would go: it cannot be made.
        std::fs::create_dir(d.path().join("session.json.v1")).unwrap();
        let s = store(d.path());
        assert_eq!(s.load().tabs.len(), 1);
        assert!(s.is_read_only());
        s.save(&one("https://b/"));
        s.flush();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), old);
    }
}
