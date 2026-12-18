//! The tables and their migrations. `PRAGMA user_version` holds the number of migrations applied; each
//! migration runs in its own transaction with the new number, so a crash leaves the file at one version or
//! the next. Migrations only go forward. A file of a newer version than [`VERSION`] is refused, never
//! changed: an older build must not damage what a newer one wrote.
//!
//! A new table is the next migration: append to [`MIGRATIONS`], never edit one that shipped.

use rusqlite::Connection;

/// The migrations, in order: `MIGRATIONS[n]` takes the file from version `n` to `n + 1`.
pub const MIGRATIONS: &[&str] = &[
    // 1: history (one row per address, one per visit) and bookmarks (folders one level deep).
    "CREATE TABLE urls (
        id INTEGER PRIMARY KEY,
        url TEXT NOT NULL UNIQUE,
        title TEXT NOT NULL DEFAULT '',
        visit_count INTEGER NOT NULL DEFAULT 0,
        last_visit INTEGER NOT NULL DEFAULT 0,
        last_seq INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX urls_by_last_visit ON urls (last_visit DESC, last_seq DESC);
    CREATE TABLE visits (
        id INTEGER PRIMARY KEY,
        url_id INTEGER NOT NULL REFERENCES urls (id) ON DELETE CASCADE,
        time INTEGER NOT NULL
    );
    CREATE INDEX visits_by_time ON visits (time);
    CREATE INDEX visits_by_url ON visits (url_id);
    CREATE TABLE bookmarks (
        id INTEGER PRIMARY KEY,
        parent INTEGER REFERENCES bookmarks (id) ON DELETE CASCADE,
        folder INTEGER NOT NULL DEFAULT 0,
        url TEXT NOT NULL DEFAULT '',
        title TEXT NOT NULL DEFAULT '',
        position INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX bookmarks_by_url ON bookmarks (url);",
    // 2: the suggestions walk the most visited first, so a common text stops at the candidate cap.
    "CREATE INDEX urls_by_visits ON urls (visit_count DESC, last_visit DESC);",
    // 3: downloads (PR 6), one row per download, the newest first in the list.
    "CREATE TABLE downloads (
        id INTEGER PRIMARY KEY,
        url TEXT NOT NULL DEFAULT '',
        path TEXT NOT NULL DEFAULT '',
        state TEXT NOT NULL DEFAULT '',
        received INTEGER NOT NULL DEFAULT 0,
        total INTEGER NOT NULL DEFAULT -1,
        started INTEGER NOT NULL DEFAULT 0,
        ended INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX downloads_by_started ON downloads (started DESC, id DESC);",
    // 4: site permissions (look pick 16A): the answer kept for an origin and a kind (1 always allow, 0 block).
    "CREATE TABLE permissions (
        origin TEXT NOT NULL,
        kind TEXT NOT NULL,
        allow INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (origin, kind)
    );",
];

/// The version this build writes.
pub const VERSION: i64 = MIGRATIONS.len() as i64;

/// Why the schema could not be brought up to date.
#[derive(Debug, PartialEq, Eq)]
pub enum SchemaError {
    /// The file was written by a newer build (its version is given).
    Newer(i64),
    /// SQLite refused a step.
    Sql(String),
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SchemaError::Newer(v) => write!(
                f,
                "the file is of version {v}, newer than this build's {VERSION}"
            ),
            SchemaError::Sql(e) => write!(f, "{e}"),
        }
    }
}

/// The file's version.
pub fn version(conn: &Connection) -> Result<i64, SchemaError> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| SchemaError::Sql(e.to_string()))
}

/// Brings the file to [`VERSION`] with `migrations` (the real list, or a test's). The answer is the version it
/// was at.
pub fn migrate_with(conn: &mut Connection, migrations: &[&str]) -> Result<i64, SchemaError> {
    let at = version(conn)?;
    let target = migrations.len() as i64;
    if at > target {
        return Err(SchemaError::Newer(at));
    }
    let sql = |e: rusqlite::Error| SchemaError::Sql(e.to_string());
    for (n, step) in migrations.iter().enumerate().skip(at.max(0) as usize) {
        let tx = conn.transaction().map_err(sql)?;
        tx.execute_batch(step).map_err(sql)?;
        tx.pragma_update(None, "user_version", n as i64 + 1)
            .map_err(sql)?;
        tx.commit().map_err(sql)?;
    }
    Ok(at)
}

/// Brings the file to [`VERSION`].
pub fn migrate(conn: &mut Connection) -> Result<i64, SchemaError> {
    migrate_with(conn, MIGRATIONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(conn: &Connection) -> Vec<String> {
        let mut st = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn a_new_file_gets_every_table_and_the_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(migrate(&mut conn), Ok(0));
        assert_eq!(version(&conn), Ok(VERSION));
        assert_eq!(
            tables(&conn),
            ["bookmarks", "downloads", "permissions", "urls", "visits"]
        );
        // A second run does nothing.
        assert_eq!(migrate(&mut conn), Ok(VERSION));
    }

    #[test]
    fn a_later_migration_runs_on_an_older_file_and_keeps_its_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute("INSERT INTO urls (url) VALUES ('https://a.example/')", [])
            .unwrap();
        let mut more: Vec<&str> = MIGRATIONS.to_vec();
        more.push("CREATE TABLE later (id INTEGER PRIMARY KEY);");
        assert_eq!(migrate_with(&mut conn, &more), Ok(VERSION));
        assert_eq!(version(&conn), Ok(VERSION + 1));
        assert!(tables(&conn).contains(&"later".to_string()));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM urls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_newer_file_is_refused_and_left_alone() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.pragma_update(None, "user_version", VERSION + 3)
            .unwrap();
        assert_eq!(migrate(&mut conn), Err(SchemaError::Newer(VERSION + 3)));
        assert_eq!(version(&conn), Ok(VERSION + 3));
        assert_eq!(
            tables(&conn),
            ["bookmarks", "downloads", "permissions", "urls", "visits"]
        );
    }

    #[test]
    fn a_failed_migration_leaves_the_version_where_it_was() {
        let mut conn = Connection::open_in_memory().unwrap();
        let bad = ["CREATE TABLE a (id INTEGER);", "CREATE TABLE b (; nonsense"];
        assert!(matches!(
            migrate_with(&mut conn, &bad),
            Err(SchemaError::Sql(_))
        ));
        assert_eq!(version(&conn), Ok(1));
    }
}
