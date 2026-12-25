//! Copies of the records in `<profile>\backups` (docs/installer.md): one folder per UTC day with `browser.db` and the
//! small files beside it, one copy of `browser.db` before a migration, and the last good day kept apart when the file
//! was found damaged. There is no restore button: the files are put back by hand.
//!
//! All of it runs on the store's own thread, in the queue's order, so a copy and a delete never cross. What the
//! person deletes is deleted in every copy too ([`forget`]); the bookmarks in them stay.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::{Write, downloads, history, permissions};

/// The daily folders kept.
pub const KEEP_DAILY: usize = 7;
/// The copies from before a migration kept.
pub const KEEP_BEFORE: usize = 3;
/// The largest file beside the database that is copied.
const FILE_MAX: u64 = 64 * 1024 * 1024;
const DB: &str = "browser.db";
const SESSION: &str = "session.json";
const SETTINGS: &str = "settings.json";
const TMP: &str = "tmp";

/// The UTC day of `now_ms` (ms since the Unix epoch) as `YYYY-MM-DD`.
pub fn day_name(now_ms: i64) -> String {
    // Days to a date, for the Gregorian calendar (years counted from 1 March, in eras of 400 years).
    let z = now_ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Whether `s` is a day as [`day_name`] writes it.
fn is_day(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// The day in a `before-v<n>-<day>` name.
fn before_day(name: &str) -> Option<&str> {
    let (version, day) = name.strip_prefix("before-v")?.split_once('-')?;
    let number = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
    (number && is_day(day)).then_some(day)
}

/// The folders in `root`, by name.
fn folders(root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// Removes what a copy that never ended left.
fn drop_unfinished(root: &Path) {
    for name in folders(root) {
        if Path::new(&name).extension().is_some_and(|e| e == TMP)
            && let Err(e) = fs::remove_dir_all(root.join(&name))
        {
            log::warn!("an unfinished backup could not be removed: {e}");
        }
    }
}

/// Makes the folder `name` in `root` with a copy of `conn` and of `files`: whole, or not at all.
fn copy(conn: &Connection, root: &Path, name: &str, files: &[PathBuf]) -> Result<(), String> {
    drop_unfinished(root);
    let tmp = root.join(format!("{name}.{TMP}"));
    let made = (|| {
        fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let db = tmp.join(DB);
        let db = db.to_str().ok_or("the folder's name is not Unicode")?;
        // One whole file, with the rows still in the write-ahead log.
        conn.execute("VACUUM INTO ?1", [db])
            .map_err(|e| e.to_string())?;
        for file in files {
            let Some(to) = file.file_name() else { continue };
            // Opened to share, unlike a file copy: the app may put a new file in its place meanwhile.
            let bytes = match fs::File::open(file) {
                Ok(f) => fb_guard::read_capped(f, FILE_MAX).map_err(|e| e.to_string())?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.to_string()),
            };
            fs::write(tmp.join(to), bytes).map_err(|e| e.to_string())?;
        }
        fs::rename(&tmp, root.join(name)).map_err(|e| e.to_string())
    })();
    if made.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    made
}

/// The day's copy. False: there is one already, and nothing is done.
pub fn daily(conn: &Connection, root: &Path, day: &str, files: &[PathBuf]) -> Result<bool, String> {
    if !is_day(day) {
        return Err(format!("not a day: {day}"));
    }
    if root.join(day).exists() {
        return Ok(false);
    }
    copy(conn, root, day, files)?;
    prune(root);
    Ok(true)
}

/// A copy of the file as version `from` left it, before its tables are changed. One of the same name is kept.
pub fn before_migration(
    conn: &Connection,
    root: &Path,
    from: i64,
    day: &str,
) -> Result<(), String> {
    let name = format!("before-v{from}-{day}");
    if root.join(&name).exists() {
        return Ok(());
    }
    copy(conn, root, &name, &[])?;
    prune(root);
    Ok(())
}

/// Removes the oldest copies past the limits. Only folders with the names written here are ever removed.
fn prune(root: &Path) {
    let all = folders(root);
    let mut days: Vec<&String> = all.iter().filter(|n| is_day(n)).collect();
    let mut before: Vec<&String> = all.iter().filter(|n| before_day(n).is_some()).collect();
    days.sort();
    before.sort_by(|a, b| (before_day(a), a).cmp(&(before_day(b), b)));
    let old = days[..days.len().saturating_sub(KEEP_DAILY)].iter();
    for name in old.chain(&before[..before.len().saturating_sub(KEEP_BEFORE)]) {
        if let Err(e) = fs::remove_dir_all(root.join(name)) {
            log::warn!("the old backup {name} could not be removed: {e}");
        }
    }
}

/// The live file was damaged and a new, empty one takes its place: the newest daily copy is kept apart for good, so
/// the copies of the new file never push it out.
pub fn keep_after_damage(root: &Path) {
    let Some(day) = folders(root).into_iter().filter(|n| is_day(n)).max() else {
        return;
    };
    let kept = root.join(format!("damaged-{day}"));
    if kept.exists() {
        return;
    }
    match fs::rename(root.join(&day), &kept) {
        Ok(()) => log::warn!("the last good backup is kept as {}", kept.display()),
        Err(e) => log::warn!("the last good backup could not be kept apart: {e}"),
    }
}

/// Whether `w` deletes what the person did not want kept.
fn deletes(w: &Write) -> bool {
    match w {
        Write::DeleteUrl(_)
        | Write::DeleteRange { .. }
        | Write::DeleteSite(_)
        | Write::ClearHistory
        | Write::RemoveDownload(_)
        | Write::ClearDownloads { .. }
        | Write::RemovePermission { .. } => true,
        Write::Visit { .. }
        | Write::Title { .. }
        | Write::ImportVisits(_)
        | Write::PutBookmark(_)
        // A bookmark removed by a slip is what a backup is for.
        | Write::RemoveBookmark(_)
        | Write::PutDownload(_)
        | Write::PutPermission(_) => false,
    }
}

/// Does the delete `w` in every copy. A copy that cannot be changed is removed, never left as it was.
pub fn forget(root: &Path, w: &Write) {
    if !deletes(w) {
        return;
    }
    drop_unfinished(root);
    for name in folders(root) {
        let dir = root.join(name);
        let db = dir.join(DB);
        if db.exists()
            && let Err(e) = forget_in(&db, w)
        {
            log::warn!("a delete did not reach a backup, which is removed: {e}");
            remove(&db);
        }
        match w {
            // The open and the closed tabs.
            Write::ClearHistory => remove(&dir.join(SESSION)),
            // The tabs, and what the settings keep per site.
            Write::DeleteSite(origins) => {
                for file in [SESSION, SETTINGS] {
                    let file = dir.join(file);
                    if file.exists() && names_any(&file, origins) {
                        remove(&file);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The delete in one copy, as [`crate::Store::apply`] does it. The copy keeps its version: it is never migrated.
fn forget_in(db: &Path, w: &Write) -> rusqlite::Result<()> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // The deletes below name the visits themselves. With the keys on, a clear goes row by row: seconds for each copy.
    conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    let has = |table: &str| {
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get::<_, bool>(0),
        )
    };
    match w {
        Write::DeleteUrl(url) => history::delete_url(&conn, url),
        Write::DeleteRange { from, to } => history::delete_range(&conn, *from, *to),
        Write::DeleteSite(origins) => history::delete_site(&conn, origins),
        Write::ClearHistory => history::clear(&conn),
        // An older copy has no such table.
        Write::RemoveDownload(id) if has("downloads")? => downloads::remove(&conn, *id),
        Write::ClearDownloads { from, to } if has("downloads")? => {
            downloads::clear_range(&conn, *from, *to)
        }
        Write::RemovePermission { origin, kind } if has("permissions")? => {
            permissions::remove(&conn, origin, kind)
        }
        _ => Ok(()),
    }
}

/// Whether the file holds one of `origins`, or cannot be read to know.
fn names_any(file: &Path, origins: &[String]) -> bool {
    let text = fs::File::open(file)
        .ok()
        .and_then(|f| fb_guard::read_capped_string(f, FILE_MAX).ok());
    text.is_none_or(|t| origins.iter().any(|o| !o.is_empty() && t.contains(o)))
}

fn remove(file: &Path) {
    if let Err(e) = fs::remove_file(file)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("{} could not be removed: {e}", file.display());
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
mod tests;
