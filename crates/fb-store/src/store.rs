//! [`Store`]: the one connection to `browser.db`. WAL mode (a reader never waits on a writer), `synchronous =
//! NORMAL` (a commit is safe from a crash of the app; only a power loss may lose the last ones), foreign keys
//! on (a folder's removal takes its pages), and reads through a memory map of the file.
//!
//! A file that is not a database is set aside as `browser.db.bad` and a new one is made, so the browser keeps
//! working. A file of a newer version is refused and left alone: the store is then not open for this run.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::schema::{SchemaError, migrate};
use crate::{Answer, Read, Write, bookmarks, history, rank};

/// The most bookmarks read at the start.
pub const BOOKMARKS_MAX: usize = 100_000;

/// Why the store could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// The file belongs to a newer build (its version).
    Newer(i64),
    /// SQLite or the file system refused.
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Newer(v) => write!(
                f,
                "browser.db is of version {v}, newer than this build's {}: left alone, nothing is recorded",
                crate::schema::VERSION
            ),
            OpenError::Failed(e) => write!(f, "{e}"),
        }
    }
}

pub struct Store {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Store {
    /// Opens (or makes) the file at `path` and brings it up to date.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        match Self::open_once(path) {
            Err(OpenError::Failed(why)) if is_not_a_database(&why) => {
                let bad = path.with_extension("db.bad");
                log::warn!(
                    "browser.db is damaged ({why}): set aside as {}",
                    bad.display()
                );
                std::fs::rename(path, &bad)
                    .map_err(|e| OpenError::Failed(format!("the damaged file: {e}")))?;
                for side in ["db-wal", "db-shm"] {
                    let _ = std::fs::remove_file(path.with_extension(side));
                }
                Self::open_once(path)
            }
            other => other,
        }
    }

    fn open_once(path: &Path) -> Result<Self, OpenError> {
        let failed = |e: rusqlite::Error| OpenError::Failed(e.to_string());
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(failed)?;
        let mut s = Self {
            conn,
            path: Some(path.to_path_buf()),
        };
        s.prepare()?;
        Ok(s)
    }

    /// A store in memory (tests).
    pub fn in_memory() -> Result<Self, OpenError> {
        let conn = Connection::open_in_memory().map_err(|e| OpenError::Failed(e.to_string()))?;
        let mut s = Self { conn, path: None };
        s.prepare()?;
        Ok(s)
    }

    fn prepare(&mut self) -> Result<(), OpenError> {
        let failed = |e: rusqlite::Error| OpenError::Failed(e.to_string());
        self.conn
            .busy_timeout(std::time::Duration::from_secs(2))
            .map_err(failed)?;
        // The journal mode answers with a row (the mode now).
        let _: String = self
            .conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(failed)?;
        self.conn
            .execute_batch(
                // Reads map the file (the system's file cache, not the app's own memory), so a search over a
                // large history reads pages without copying each into SQLite's small page cache.
                "PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA mmap_size = 268435456;",
            )
            .map_err(failed)?;
        match migrate(&mut self.conn) {
            Ok(_) => Ok(()),
            Err(SchemaError::Newer(v)) => Err(OpenError::Newer(v)),
            Err(SchemaError::Sql(e)) => Err(OpenError::Failed(e)),
        }
    }

    /// The file, when there is one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Applies one write.
    pub fn apply(&self, w: &Write) -> rusqlite::Result<()> {
        match w {
            Write::Visit { url, title, time } => {
                history::record_visit(&self.conn, url, title, *time)
            }
            Write::Title { url, title } => history::set_title(&self.conn, url, title),
            Write::DeleteUrl(url) => history::delete_url(&self.conn, url),
            Write::DeleteRange { from, to } => history::delete_range(&self.conn, *from, *to),
            Write::ClearHistory => history::clear(&self.conn),
            Write::PutBookmark(b) => bookmarks::put(&self.conn, b),
            Write::RemoveBookmark(id) => bookmarks::remove(&self.conn, *id),
        }
    }

    /// Answers one read.
    pub fn answer(&self, r: &Read) -> Answer {
        let result = match r {
            Read::Bookmarks => bookmarks::load(&self.conn, BOOKMARKS_MAX).map(Answer::Bookmarks),
            Read::History { text, limit } => {
                history::search(&self.conn, text, *limit).map(Answer::History)
            }
            Read::Suggest { text, now, limit } => {
                rank::suggest(&self.conn, text, *now, *limit).map(Answer::Suggest)
            }
        };
        result.unwrap_or_else(|e| Answer::Failed(e.to_string()))
    }
}

/// SQLite said the file is not a database (`SQLITE_NOTADB`, or a damaged image).
fn is_not_a_database(why: &str) -> bool {
    why.contains("not a database") || why.contains("malformed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HistoryEntry, schema};

    fn visit(s: &Store, url: &str, title: &str, time: i64) {
        s.apply(&Write::Visit {
            url: url.into(),
            title: title.into(),
            time,
        })
        .unwrap();
    }

    fn history(s: &Store, text: &str) -> Vec<HistoryEntry> {
        match s.answer(&Read::History {
            text: text.into(),
            limit: 100,
        }) {
            Answer::History(h) => h,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_file_keeps_history_across_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        {
            let s = Store::open(&path).unwrap();
            visit(&s, "https://a.example/", "A", 1);
            visit(&s, "https://b.example/", "B", 2);
        }
        let s = Store::open(&path).unwrap();
        let h = history(&s, "");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].url, "https://b.example/");
    }

    #[test]
    fn a_damaged_file_is_set_aside_and_a_new_one_made() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        std::fs::write(
            &path,
            b"this is not a database, it is a short text file. ".repeat(200),
        )
        .unwrap();
        let s = Store::open(&path).unwrap();
        assert!(history(&s, "").is_empty());
        assert!(dir.path().join("browser.db.bad").is_file());
    }

    #[test]
    fn a_newer_file_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        {
            let s = Store::open(&path).unwrap();
            visit(&s, "https://a.example/", "A", 1);
            s.conn
                .pragma_update(None, "user_version", schema::VERSION + 1)
                .unwrap();
        }
        assert!(matches!(Store::open(&path), Err(OpenError::Newer(_))));
        // Still the newer build's file, with its rows.
        let conn = Connection::open(&path).unwrap();
        assert_eq!(schema::version(&conn), Ok(schema::VERSION + 1));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM urls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn clearing_history_shrinks_the_file_after_the_vacuum() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let s = Store::open(&path).unwrap();
        let size = || {
            std::fs::metadata(&path).unwrap().len()
                + std::fs::metadata(path.with_extension("db-wal")).map_or(0, |m| m.len())
        };
        let title = "a page title of some length ".repeat(8);
        for i in 0..3000 {
            visit(&s, &format!("https://site.example/page/{i}"), &title, i);
        }
        // Folded into the main file first, so the size compared is the file's.
        s.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        let before = size();
        s.apply(&Write::ClearHistory).unwrap();
        assert!(history(&s, "").is_empty());
        let after = size();
        assert!(
            after * 4 < before,
            "the file did not shrink: {before} then {after} bytes"
        );
    }

    #[test]
    fn a_hundred_thousand_rows_are_searched_within_50_ms() {
        // A file, as the app has it (its page cache, its log), not a store in memory.
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("browser.db")).unwrap();
        {
            let tx = s.conn.unchecked_transaction().unwrap();
            for i in 0..100_000i64 {
                crate::history::record_visit(
                    &tx,
                    &format!("https://site{}.example/page/{i}", i % 1000),
                    &format!("Page number {i} about topic {}", i % 100),
                    i,
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let n: i64 = s
            .conn
            .query_row("SELECT COUNT(*) FROM urls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 100_000);
        // A common word (stops at the limit), a rare one (reads every row), two words, and the suggestions.
        let reads = [
            Read::History {
                text: "topic".into(),
                limit: 200,
            },
            Read::History {
                text: "page/99999".into(),
                limit: 200,
            },
            Read::History {
                text: "site7 topic 42".into(),
                limit: 200,
            },
            Read::Suggest {
                text: "number 4242".into(),
                now: 100_000,
                limit: 8,
            },
        ];
        for r in &reads {
            // The best of three runs: the first may meet a cold cache on a busy machine.
            let best = (0..3)
                .map(|_| {
                    let t0 = std::time::Instant::now();
                    let a = s.answer(r);
                    assert!(!matches!(a, Answer::Failed(_)), "{a:?}");
                    t0.elapsed()
                })
                .min()
                .unwrap();
            println!("{r:?}: {best:?}");
            assert!(
                best < std::time::Duration::from_millis(50),
                "{r:?} took {best:?}"
            );
        }
        match s.answer(&reads[1]) {
            Answer::History(h) => {
                assert_eq!(h.len(), 1);
                assert_eq!(h[0].url, "https://site999.example/page/99999");
            }
            other => panic!("{other:?}"),
        }
    }
}
