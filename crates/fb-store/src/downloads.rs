//! Downloads: one row per download the app saved (or tried to), so the downloads list (Ctrl+J) comes back after
//! a restart (spec section 8). The engine has no downloads store: the app writes a row when a download starts
//! and again at each change of state (never on every byte, so a download does not turn into a stream of
//! commits). Text is capped going in and coming out, as the history's is.

use rusqlite::{Connection, params};

use crate::{URL_MAX, cap};

/// The longest file path kept (in characters).
pub const PATH_MAX: usize = 4096;
/// The longest state word kept (in characters): the words are the app's own and short.
pub const STATE_MAX: usize = 64;
/// The most rows read for the list.
pub const DOWNLOADS_MAX: usize = 500;

/// One download as the file keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadRow {
    /// The app's id for it (stays the same across runs).
    pub id: i64,
    /// Where it came from (capped at [`URL_MAX`]).
    pub url: String,
    /// The file it is saved to (capped at [`PATH_MAX`]).
    pub path: String,
    /// The app's word for its state (`running`, `paused`, `done`, `cancelled`, `failed:<reason>`,
    /// `interrupted`).
    pub state: String,
    pub received: i64,
    /// The size the server gave; -1 when it gave none.
    pub total: i64,
    /// When it started and when it ended (ms since the Unix epoch; 0: not ended).
    pub started: i64,
    pub ended: i64,
}

/// Writes a download (new or changed, by its id).
pub(crate) fn put(conn: &Connection, d: &DownloadRow) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO downloads (id, url, path, state, received, total, started, ended)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (id) DO UPDATE SET url = ?2, path = ?3, state = ?4, received = ?5, total = ?6,
         started = ?7, ended = ?8",
        params![
            d.id,
            cap(&d.url, URL_MAX),
            cap(&d.path, PATH_MAX),
            cap(&d.state, STATE_MAX),
            d.received.max(0),
            d.total.max(-1),
            d.started,
            d.ended
        ],
    )?;
    Ok(())
}

/// Removes one download from the list (the file on disk stays).
pub(crate) fn remove(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM downloads WHERE id = ?1", [id])?;
    Ok(())
}

/// Removes the downloads started in `from..to` from the list, but for those under way (the files on disk stay). Done
/// here and not row by row: the app's list holds the newest [`DOWNLOADS_MAX`] only.
pub(crate) fn clear_range(conn: &Connection, from: i64, to: i64) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM downloads WHERE started >= ?1 AND started < ?2
         AND state NOT IN ('running', 'paused')",
        params![from, to],
    )?;
    Ok(())
}

/// [`clear_range`] in a backup: nothing is under way in one, so a row that says so was only copied at the time.
pub(crate) fn clear_range_of_copy(conn: &Connection, from: i64, to: i64) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM downloads WHERE started >= ?1 AND started < ?2",
        params![from, to],
    )?;
    Ok(())
}

/// The newest downloads first, at most `limit` (and never more than [`DOWNLOADS_MAX`]).
pub(crate) fn load(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<DownloadRow>> {
    let limit = limit.min(DOWNLOADS_MAX);
    let mut st = conn.prepare(&format!(
        "SELECT id, substr(url, 1, {URL_MAX}), substr(path, 1, {PATH_MAX}), substr(state, 1, {STATE_MAX}),
                received, total, started, ended
         FROM downloads ORDER BY started DESC, id DESC LIMIT {limit}"
    ))?;
    let rows = st.query_map([], |r| {
        Ok(DownloadRow {
            id: r.get(0)?,
            url: r.get(1)?,
            path: r.get(2)?,
            state: r.get(3)?,
            received: r.get(4)?,
            total: r.get(5)?,
            started: r.get(6)?,
            ended: r.get(7)?,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;

    fn conn() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        c
    }

    #[test]
    fn a_range_is_cleared_past_the_list_and_keeps_what_runs() {
        let c = conn();
        let done = |id, started| DownloadRow {
            state: "done".into(),
            ..row(id, started)
        };
        for i in 0..=(DOWNLOADS_MAX as i64) {
            put(&c, &done(i, 1000 + i)).unwrap();
        }
        put(&c, &row(9000, 1500)).unwrap();
        put(&c, &done(9001, 10)).unwrap();
        put(&c, &done(9002, 9999)).unwrap();
        clear_range(&c, 1000, 9999).unwrap();
        let ids: Vec<i64> = load(&c, 600).unwrap().iter().map(|d| d.id).collect();
        assert_eq!(ids, [9002, 9000, 9001]);
    }

    fn row(id: i64, started: i64) -> DownloadRow {
        DownloadRow {
            id,
            url: format!("https://a.example/{id}.zip"),
            path: format!(r"C:\d\{id}.zip"),
            state: "running".into(),
            received: 0,
            total: 100,
            started,
            ended: 0,
        }
    }

    #[test]
    fn a_row_is_written_changed_and_read_back_newest_first() {
        let c = conn();
        put(&c, &row(1, 10)).unwrap();
        put(&c, &row(2, 20)).unwrap();
        let mut done = row(1, 10);
        done.state = "done".into();
        done.received = 100;
        done.ended = 15;
        put(&c, &done).unwrap();
        let all = load(&c, 10).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, 2);
        assert_eq!(all[1], done);
    }

    #[test]
    fn a_removed_row_is_gone_and_others_stay() {
        let c = conn();
        put(&c, &row(1, 10)).unwrap();
        put(&c, &row(2, 20)).unwrap();
        remove(&c, 1).unwrap();
        remove(&c, 99).unwrap();
        let all = load(&c, 10).unwrap();
        assert_eq!(all.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn long_text_is_capped_going_in_and_the_limit_holds() {
        let c = conn();
        let mut r = row(1, 10);
        r.url = format!("https://a.example/{}", "x".repeat(URL_MAX * 2));
        r.path = "p".repeat(PATH_MAX * 2);
        r.state = "s".repeat(STATE_MAX * 2);
        r.total = -50;
        r.received = -3;
        put(&c, &r).unwrap();
        for id in 2..20 {
            put(&c, &row(id, id)).unwrap();
        }
        let back = load(&c, 1000).unwrap();
        assert_eq!(back.len(), 19);
        let one = back.iter().find(|x| x.id == 1).unwrap();
        assert_eq!(one.url.chars().count(), URL_MAX);
        assert_eq!(one.path.chars().count(), PATH_MAX);
        assert_eq!(one.state.chars().count(), STATE_MAX);
        assert_eq!((one.total, one.received), (-1, 0));
        assert_eq!(load(&c, 5).unwrap().len(), 5);
    }

    #[test]
    fn text_a_damaged_file_made_too_long_is_capped_coming_out() {
        let c = conn();
        c.execute(
            "INSERT INTO downloads (id, url, path, state, received, total, started, ended)
             VALUES (1, ?1, ?2, ?3, 0, -1, 1, 0)",
            params![
                "u".repeat(URL_MAX + 10),
                "p".repeat(PATH_MAX + 10),
                "s".repeat(STATE_MAX + 10)
            ],
        )
        .unwrap();
        let back = load(&c, 10).unwrap();
        assert_eq!(back[0].url.len(), URL_MAX);
        assert_eq!(back[0].path.len(), PATH_MAX);
        assert_eq!(back[0].state.len(), STATE_MAX);
    }
}
