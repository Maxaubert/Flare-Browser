//! Copies of the records in `<profile>\backups` (docs/installer.md): one folder per UTC day with `browser.db` and the
//! small files beside it, one copy of `browser.db` before a migration, and the last good day kept apart when the file
//! was found damaged. There is no restore button: the files are put back by hand.
//!
//! All of it runs on the store's own thread, in the queue's order, so a copy and a delete never cross. What the
//! person deletes is deleted in every copy too (`forget.rs`).

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

/// The daily folders kept.
pub const KEEP_DAILY: usize = 7;
/// The copies from before a migration kept.
pub const KEEP_BEFORE: usize = 3;
/// The room a backup leaves on the drive for everything else.
pub const RESERVE: u64 = 256 * 1024 * 1024;
/// The largest file beside the database that is copied.
pub(crate) const FILE_MAX: u64 = 64 * 1024 * 1024;
pub(crate) const DB: &str = "browser.db";
pub(crate) const SESSION: &str = "session.json";
pub(crate) const SETTINGS: &str = "settings.json";
pub(crate) const TMP: &str = "tmp";
/// How a copy is put back, in the folder itself: the first step closes the browser, and its settings page with it.
pub const HELP: &str = "How to restore.txt";
const HELP_TEXT: &str = "How to put a backup back\r\n\
\r\n\
1. Close every window of the browser.\r\n\
2. In this folder, open the folder of the day you want. Its name is the date.\r\n\
3. Copy its files.\r\n\
4. Go up one folder from this one: that is the profile folder.\r\n\
5. Delete browser.db-wal and browser.db-shm there, if you see them.\r\n\
6. Paste the copied files there, and let Windows replace the old ones.\r\n\
7. Start the browser.\r\n\
\r\n\
What the files hold:\r\n\
browser.db: history, bookmarks and the downloads list\r\n\
session.json: the open tabs\r\n\
settings.json: the settings\r\n\
\r\n\
To put back only one of them, copy only that file. Step 5 is for browser.db.\r\n";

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
pub(crate) fn folders(root: &Path) -> Vec<String> {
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
pub(crate) fn drop_unfinished(root: &Path) {
    for name in folders(root) {
        if Path::new(&name).extension().is_some_and(|e| e == TMP)
            && let Err(e) = fs::remove_dir_all(root.join(&name))
        {
            log::warn!("an unfinished backup could not be removed: {e}");
        }
    }
}

/// Writes what `conn` holds to the new file `to`, and nothing else: with this setting, which the new file takes, SQLite
/// leaves nothing of the rows it moves in the free space. The live file has it always.
pub(crate) fn write_whole(conn: &Connection, to: &str) -> rusqlite::Result<()> {
    conn.pragma_update(None, "secure_delete", true)?;
    conn.execute("VACUUM INTO ?1", [to]).map(|_| ())
}

/// The bytes of the rows `conn` holds, those still in the write-ahead log too.
pub(crate) fn size_of(conn: &Connection) -> rusqlite::Result<u64> {
    let ask = |name: &str| conn.pragma_query_value(None, name, |r| r.get::<_, i64>(0));
    let pages = ask("page_count")? - ask("freelist_count")?;
    Ok(u64::try_from(pages.saturating_mul(ask("page_size")?)).unwrap_or(0))
}

/// The room left on the drive of `root` (the folder may not be there yet).
pub(crate) fn room(root: &Path) -> Option<u64> {
    fb_win::disk::free_space(root.parent()?)
}

/// Looks for the room of one more copy, as `free` tells it, and [`RESERVE`]. When there is too little, the oldest daily
/// copies go first, one by one and never the newest: a full disk must not stay full of old copies.
fn make_room(
    conn: &Connection,
    root: &Path,
    files: &[PathBuf],
    free: &dyn Fn() -> Option<u64>,
) -> Result<(), String> {
    let beside: u64 = (files.iter())
        .filter_map(|f| fs::metadata(f).ok())
        .map(|m| m.len())
        .sum();
    let need = size_of(conn).map_err(|e| e.to_string())? + beside + RESERVE;
    // A drive that does not say has room.
    let enough = || free().is_none_or(|n| n >= need);
    if enough() {
        return Ok(());
    }
    // What a copy that never ended left holds room too.
    drop_unfinished(root);
    let mut days: Vec<String> = folders(root).into_iter().filter(|n| is_day(n)).collect();
    days.sort();
    days.pop();
    for name in days {
        if enough() {
            return Ok(());
        }
        log::warn!("the disk is nearly full: the old backup {name} goes");
        remove_copy(root, &name);
    }
    if enough() {
        Ok(())
    } else {
        Err("the disk is nearly full".into())
    }
}

/// Puts [`HELP`] beside the copies, when it is not there as it should be.
fn write_help(root: &Path) {
    let file = root.join(HELP);
    if fs::read(&file).is_ok_and(|b| b == HELP_TEXT.as_bytes()) {
        return;
    }
    if let Err(e) = fs::write(&file, HELP_TEXT) {
        log::warn!("the steps to put a backup back could not be written: {e}");
    }
}

fn remove_copy(root: &Path, name: &str) {
    if let Err(e) = fs::remove_dir_all(root.join(name)) {
        log::warn!("the old backup {name} could not be removed: {e}");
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
        write_whole(conn, db).map_err(|e| e.to_string())?;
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

/// The day's copy. False: there is one already, and nothing is done. `free`: the room on the drive ([`room`]).
pub(crate) fn daily(
    conn: &Connection,
    root: &Path,
    day: &str,
    files: &[PathBuf],
    free: &dyn Fn() -> Option<u64>,
) -> Result<bool, String> {
    if !is_day(day) {
        return Err(format!("not a day: {day}"));
    }
    if root.join(day).exists() {
        write_help(root);
        return Ok(false);
    }
    make_room(conn, root, files, free)?;
    // The old ones go after it: a copy that fails never costs a good one.
    copy(conn, root, day, files)?;
    write_help(root);
    prune(root);
    Ok(true)
}

/// A copy of the file as version `from` left it, before its tables are changed. One of the same name is kept.
pub(crate) fn before_migration(
    conn: &Connection,
    root: &Path,
    from: i64,
    day: &str,
    free: &dyn Fn() -> Option<u64>,
) -> Result<(), String> {
    let name = format!("before-v{from}-{day}");
    if root.join(&name).exists() {
        return Ok(());
    }
    make_room(conn, root, &[], free)?;
    copy(conn, root, &name, &[])?;
    write_help(root);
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
        remove_copy(root, name);
    }
}

/// The name of the copy `day` once it is kept apart for good.
pub(crate) fn damaged_name(day: &str) -> String {
    format!("damaged-{day}")
}

/// The live file was damaged and a new, empty one takes its place: the newest daily copy is kept apart for good, so
/// the copies of the new file never push it out.
pub fn keep_after_damage(root: &Path) {
    let Some(day) = folders(root).into_iter().filter(|n| is_day(n)).max() else {
        return;
    };
    let kept = root.join(damaged_name(&day));
    if kept.exists() {
        return;
    }
    match fs::rename(root.join(&day), &kept) {
        Ok(()) => log::warn!("the last good backup is kept as {}", kept.display()),
        Err(e) => log::warn!("the last good backup could not be kept apart: {e}"),
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
pub(crate) mod tests;
