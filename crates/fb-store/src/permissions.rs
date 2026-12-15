//! Site permissions: the answer a person gave to "may this site use its camera / microphone / location /
//! clipboard", one row per origin and kind (look pick 16A). Only "always" and "block" are kept: an allow-once
//! is never written. The words are the app's own and short; text is capped going in and coming out.

use rusqlite::{Connection, params};

use crate::cap;

/// The longest origin kept (in characters).
pub const ORIGIN_MAX: usize = 300;
/// The longest kind word kept (in characters).
pub const KIND_MAX: usize = 32;
/// The most answers read.
pub const PERMISSIONS_MAX: usize = 5000;

/// One saved answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRow {
    /// `scheme://host[:port]`.
    pub origin: String,
    /// The kind's fixed word (`camera`, `microphone`, `location`, `clipboard`).
    pub kind: String,
    /// True: always allowed. False: blocked.
    pub allow: bool,
}

/// Writes an answer (new, or the changed one of the same origin and kind). An origin that is not http or
/// https is not kept.
pub(crate) fn put(conn: &Connection, p: &PermissionRow) -> rusqlite::Result<()> {
    if !crate::web_address(&p.origin) || p.origin.chars().count() > ORIGIN_MAX {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO permissions (origin, kind, allow) VALUES (?1, ?2, ?3)
         ON CONFLICT (origin, kind) DO UPDATE SET allow = ?3",
        params![
            cap(&p.origin, ORIGIN_MAX),
            cap(&p.kind, KIND_MAX),
            p.allow as i64
        ],
    )?;
    Ok(())
}

/// Forgets one answer.
pub(crate) fn remove(conn: &Connection, origin: &str, kind: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM permissions WHERE origin = ?1 AND kind = ?2",
        params![origin, kind],
    )?;
    Ok(())
}

/// Every saved answer.
pub(crate) fn load(conn: &Connection) -> rusqlite::Result<Vec<PermissionRow>> {
    let mut st = conn.prepare(&format!(
        "SELECT substr(origin, 1, {ORIGIN_MAX}), substr(kind, 1, {KIND_MAX}), allow
         FROM permissions ORDER BY origin, kind LIMIT {PERMISSIONS_MAX}"
    ))?;
    let rows = st.query_map([], |r| {
        Ok(PermissionRow {
            origin: r.get(0)?,
            kind: r.get(1)?,
            allow: r.get::<_, i64>(2)? != 0,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;

    fn row(origin: &str, kind: &str, allow: bool) -> PermissionRow {
        PermissionRow {
            origin: origin.into(),
            kind: kind.into(),
            allow,
        }
    }

    #[test]
    fn an_answer_is_kept_changed_and_forgotten() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        put(&c, &row("https://a.example", "camera", true)).unwrap();
        put(&c, &row("https://a.example", "microphone", false)).unwrap();
        put(&c, &row("https://a.example", "camera", false)).unwrap();
        assert_eq!(
            load(&c).unwrap(),
            [
                row("https://a.example", "camera", false),
                row("https://a.example", "microphone", false)
            ]
        );
        remove(&c, "https://a.example", "camera").unwrap();
        assert_eq!(load(&c).unwrap().len(), 1);
    }

    #[test]
    fn only_a_web_origin_is_kept() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        for o in ["about:blank", "fb://settings", "file:///c:/a", ""] {
            put(&c, &row(o, "camera", true)).unwrap();
        }
        assert!(load(&c).unwrap().is_empty());
    }
}
