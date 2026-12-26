//! What the person deletes is deleted in the backups too (docs/installer.md); the bookmarks in them stay.
//!
//! The live file comes first; each copy then owes the same delete ([`Owed`]). What is owed is written to
//! `backups\owed.json` before the live delete and leaves it copy by copy, so a quit or a crash on the way is made up
//! for in the next run. Each entry names the copies there were at the time: a later copy never held what was deleted,
//! and may hold a visit made since.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::{Value, json};

use crate::backup::{
    DB, FILE_MAX, SESSION, SETTINGS, TMP, damaged_name, drop_unfinished, folders, write_whole,
};
use crate::{Write, downloads, history, permissions};

const OWED: &str = "owed.json";
/// Each site's zoom in `settings.json`: the one thing the app's own settings lose with the history.
pub const ZOOM_KEY: &str = "page_zoom";

/// A delete as `owed.json` keeps it. None: `w` deletes nothing the person did not want kept.
fn to_value(w: &Write) -> Option<Value> {
    Some(match w {
        Write::DeleteUrl(url) => json!({ "url": url }),
        Write::DeleteRange { from, to } => json!({ "range": [from, to] }),
        Write::DeleteSite(origins) => json!({ "site": origins }),
        Write::ClearHistory => json!({ "history": true }),
        Write::RemoveDownload(id) => json!({ "download": id }),
        Write::ClearDownloads { from, to } => json!({ "downloads": [from, to] }),
        Write::RemovePermission { origin, kind } => json!({ "permission": [origin, kind] }),
        Write::Visit { .. }
        | Write::Title { .. }
        | Write::ImportVisits(_)
        | Write::PutBookmark(_)
        // A bookmark removed by a slip is what a backup is for.
        | Write::RemoveBookmark(_)
        | Write::PutDownload(_)
        | Write::PutPermission(_) => return None,
    })
}

/// Whether `w` takes something out that the person wants gone.
pub(crate) fn deletes(w: &Write) -> bool {
    to_value(w).is_some() || matches!(w, Write::RemoveBookmark(_))
}

fn from_value(v: &Value) -> Option<Write> {
    let (kind, of) = v.as_object()?.iter().next()?;
    let text = |v: &Value| v.as_str().map(str::to_string);
    let range = || Some((of[0].as_i64()?, of[1].as_i64()?));
    Some(match kind.as_str() {
        "url" => Write::DeleteUrl(text(of)?),
        "range" => {
            let (from, to) = range()?;
            Write::DeleteRange { from, to }
        }
        "site" => Write::DeleteSite(of.as_array()?.iter().filter_map(text).collect()),
        "history" => Write::ClearHistory,
        "download" => Write::RemoveDownload(of.as_i64()?),
        "downloads" => {
            let (from, to) = range()?;
            Write::ClearDownloads { from, to }
        }
        "permission" => Write::RemovePermission {
            origin: text(&of[0])?,
            kind: text(&of[1])?,
        },
        _ => return None,
    })
}

struct Debt {
    write: Write,
    copies: Vec<String>,
}

/// The deletes the copies in one backups folder still owe.
pub(crate) struct Owed {
    root: PathBuf,
    debts: Vec<Debt>,
    /// The copies some of whose rows may be gone, while the file is not written anew yet.
    begun: BTreeSet<String>,
    /// The copies that could be neither changed nor removed: left until the next delete, or the next run.
    stuck: BTreeSet<String>,
    /// `owed.json` has every debt: a copy may wait for the next run.
    noted: bool,
}

impl Owed {
    /// What an earlier run left.
    pub(crate) fn load(root: PathBuf) -> Self {
        let mut owed = Self {
            debts: Vec::new(),
            begun: BTreeSet::new(),
            stuck: BTreeSet::new(),
            noted: true,
            root,
        };
        let file = owed.root.join(OWED);
        if !file.exists() {
            return owed;
        }
        let read = read_json(&file);
        let Some(list) = read.as_ref().and_then(|v| v["debts"].as_array()) else {
            log::warn!("what the backups still had to delete could not be read");
            remove(&file);
            return owed;
        };
        owed.debts = list
            .iter()
            .filter_map(|v| {
                let copies = v["copies"].as_array()?.iter();
                Some(Debt {
                    write: from_value(&v["delete"])?,
                    copies: copies
                        .filter_map(|c| Some(c.as_str()?.to_string()))
                        .collect(),
                })
            })
            .collect();
        owed.begun = (read.iter().flat_map(|v| v["begun"].as_array()))
            .flatten()
            .filter_map(|c| Some(c.as_str()?.to_string()))
            .collect();
        owed
    }

    /// Notes the delete `w` for every copy there is. Before the live file has it.
    pub(crate) fn add(&mut self, w: &Write) {
        if to_value(w).is_none() {
            return;
        }
        drop_unfinished(&self.root);
        let copies = folders(&self.root);
        if copies.is_empty() {
            return;
        }
        self.stuck.clear();
        self.debts.push(Debt {
            write: w.clone(),
            copies,
        });
        self.noted = self.save();
    }

    /// Does all that one copy owes. False: there is nothing left to do now.
    pub(crate) fn step(&mut self) -> bool {
        let Some(name) = (self.debts.iter().flat_map(|d| &d.copies))
            .find(|c| !self.stuck.contains(*c))
            .cloned()
        else {
            return false;
        };
        let again = !self.begun.insert(name.clone());
        // One that fails leaves the file as it was, with the debts it had.
        self.noted |= self.save();
        let writes: Vec<&Write> = (self.debts.iter())
            .filter(|d| d.copies.contains(&name))
            .map(|d| &d.write)
            .collect();
        // The live file may have been found damaged since, and its last copy kept under another name.
        let mut done = true;
        for dir in [&name, &damaged_name(&name)].map(|n| self.root.join(n)) {
            if dir.is_dir() {
                done &= forget_copy(&dir, &writes, again, self.noted, forget_in);
            }
        }
        if done {
            for d in &mut self.debts {
                d.copies.retain(|c| *c != name);
            }
            self.debts.retain(|d| !d.copies.is_empty());
            self.begun.remove(&name);
            self.save();
        } else {
            self.stuck.insert(name);
        }
        true
    }

    /// False: the file is as it was before.
    fn save(&self) -> bool {
        let file = self.root.join(OWED);
        if self.debts.is_empty() {
            return remove(&file);
        }
        let list: Vec<Value> = (self.debts.iter())
            .map(|d| json!({ "delete": to_value(&d.write), "copies": d.copies }))
            .collect();
        let saved = write_json(&file, &json!({ "debts": list, "begun": self.begun }));
        if let Err(e) = &saved {
            log::warn!("what the backups still have to delete could not be saved: {e}");
        }
        saved.is_ok()
    }
}

/// Whether a copy could not be changed only because the disk is full. It keeps its bookmarks and owes the delete until
/// there is room again.
fn no_room(e: &rusqlite::Error) -> bool {
    e.sqlite_error_code() == Some(ErrorCode::DiskFull)
}

/// Does `writes` in the copy at `dir`, those in its database with `forget` ([`forget_in`]). A file that cannot be
/// changed is removed, never left as it was; only a database with [`no_room`] waits, when the debt is `noted` for the
/// next run. `again`: this was begun before. False: something is still to do.
fn forget_copy(
    dir: &Path,
    writes: &[&Write],
    again: bool,
    noted: bool,
    forget: impl Fn(&Path, &[&Write]) -> rusqlite::Result<bool>,
) -> bool {
    let db = dir.join(DB);
    let mut done = true;
    if db.exists() {
        let mut waits = false;
        let changed = match forget(&db, writes) {
            Ok(changed) => changed,
            Err(e) if noted && no_room(&e) => {
                log::warn!("a delete waits for room on the disk to reach a backup: {e}");
                waits = true;
                done = false;
                false
            }
            Err(e) => {
                log::warn!("a delete did not reach a backup, which is removed: {e}");
                done = remove(&db) && remove(&dir.join(format!("{DB}-journal")));
                false
            }
        };
        if (changed || again)
            && !waits
            && db.exists()
            && let Err(e) = write_anew(&db)
        {
            log::warn!("a backup could not be written anew after a delete: {e}");
            done = false;
        }
    }
    let session = dir.join(SESSION);
    let settings = dir.join(SETTINGS);
    let mut forgotten: Vec<&String> = Vec::new();
    let mut history = false;
    for w in writes {
        match w {
            // The open and the closed tabs.
            Write::ClearHistory => {
                history = true;
                done &= remove(&session);
            }
            Write::DeleteUrl(_) | Write::DeleteRange { .. } => history = true,
            Write::DeleteSite(origins) => {
                history = true;
                forgotten.extend(origins);
            }
            _ => {}
        }
    }
    if history {
        done &= drop_zooms(&settings, &db, &forgotten);
    }
    if !forgotten.is_empty() {
        for file in [&session, &settings] {
            if file.exists() && names_any(file, &forgotten) {
                done &= remove(file);
            }
        }
    }
    done
}

fn open(db: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// The deletes in one copy's database, as [`crate::Store::apply`] does them, and whether it held any of it. The copy
/// keeps its version: it is never migrated.
fn forget_in(db: &Path, writes: &[&Write]) -> rusqlite::Result<bool> {
    let conn = open(db)?;
    // The deletes below name the visits themselves. With the keys on, a clear goes row by row: seconds for each copy.
    conn.execute_batch("PRAGMA foreign_keys = OFF")?;
    let has = |table: &str| {
        conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |r| r.get::<_, bool>(0),
        )
    };
    for w in writes {
        match w {
            Write::DeleteUrl(url) => history::delete_url(&conn, url)?,
            Write::DeleteRange { from, to } => history::delete_range(&conn, *from, *to)?,
            Write::DeleteSite(origins) => history::delete_site(&conn, origins)?,
            Write::ClearHistory => history::clear(&conn)?,
            // An older copy has no such table.
            Write::RemoveDownload(id) if has("downloads")? => downloads::remove(&conn, *id)?,
            Write::ClearDownloads { from, to } if has("downloads")? => {
                downloads::clear_range_of_copy(&conn, *from, *to)?;
            }
            Write::RemovePermission { origin, kind } if has("permissions")? => {
                permissions::remove(&conn, origin, kind)?;
            }
            _ => {}
        }
    }
    conn.query_row("SELECT total_changes() > 0", [], |r| r.get(0))
}

/// Puts a new file with the same rows in the copy's place. A delete only marks the space as free, and a copy never uses
/// it again as the live file does: the text would stay readable in it.
fn write_anew(db: &Path) -> Result<(), String> {
    let tmp = db.with_extension(TMP);
    // What an ended run left.
    remove(&tmp);
    let made = (|| {
        let conn = open(db).map_err(|e| e.to_string())?;
        let to = tmp.to_str().ok_or("the folder's name is not Unicode")?;
        write_whole(&conn, to).map_err(|e| e.to_string())?;
        // Windows replaces no open file.
        drop(conn);
        fs::rename(&tmp, db).map_err(|e| e.to_string())
    })();
    if made.is_err() {
        remove(&tmp);
    }
    made
}

/// Takes the zoom of each site out of a settings copy that neither the history nor the bookmarks beside it hold, as the
/// app does with its own after a delete, and of the `forgotten` ones. False: the file could not be changed or removed.
fn drop_zooms(settings: &Path, db: &Path, forgotten: &[&String]) -> bool {
    if !settings.exists() {
        return true;
    }
    // A file that cannot be read cannot be cleaned.
    let Some(mut v) = read_json(settings) else {
        return remove(settings);
    };
    let Some(sites) = v
        .get_mut(ZOOM_KEY)
        .and_then(|z| z.get_mut("sites"))
        .and_then(Value::as_object_mut)
    else {
        return true;
    };
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok();
    let had = sites.len();
    sites.retain(|site, _| {
        !forgotten.contains(&site)
            && conn
                .as_ref()
                .is_some_and(|c| holds_host(c, site).unwrap_or(false))
    });
    if sites.len() == had {
        return true;
    }
    match write_json(settings, &v) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("a backup of the settings could not be changed, and is removed: {e}");
            remove(settings)
        }
    }
}

/// Whether the history or the bookmarks hold an address at the host of `origin`, with or without a port or `www.`.
fn holds_host(conn: &Connection, origin: &str) -> rusqlite::Result<bool> {
    let host = origin.split_once("://").map_or(origin, |(_, h)| h);
    // Not a colon inside an IPv6 address.
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) && !port.is_empty() => h,
        _ => host,
    };
    let host = host.strip_prefix("www.").unwrap_or(host);
    for table in ["urls", "bookmarks"] {
        // A range and not a `LIKE`: the index on the address answers it.
        let mut st = conn.prepare(&format!(
            "SELECT EXISTS (SELECT 1 FROM {table} WHERE url >= ?1 AND url < ?2)"
        ))?;
        for scheme in ["https", "http"] {
            for www in ["", "www."] {
                for (end, after) in [("/", "0"), (":", ";")] {
                    let at = format!("{scheme}://{www}{host}");
                    if st.query_row([format!("{at}{end}"), format!("{at}{after}")], |r| r.get(0))? {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether the file names one of `origins`, or cannot be read to know.
fn names_any(file: &Path, origins: &[&String]) -> bool {
    let text = fs::File::open(file)
        .ok()
        .and_then(|f| fb_guard::read_capped_string(f, FILE_MAX).ok());
    text.is_none_or(|t| origins.iter().any(|o| names(&t, o)))
}

/// Whether `text` names `origin`, and not only a longer host or another port that starts as it does.
fn names(text: &str, origin: &str) -> bool {
    !origin.is_empty()
        && text.match_indices(origin).any(|(at, _)| {
            let mut after = text[at + origin.len()..].chars();
            match after.next() {
                Some('.') => !after.next().is_some_and(char::is_alphanumeric),
                Some(':') => !after.next().is_some_and(|c| c.is_ascii_digit()),
                Some(c) => !(c.is_alphanumeric() || c == '-' || c == '_'),
                None => true,
            }
        })
}

fn read_json(file: &Path) -> Option<Value> {
    let f = fs::File::open(file).ok()?;
    serde_json::from_str(&fb_guard::read_capped_string(f, FILE_MAX).ok()?).ok()
}

/// Writes the file beside itself, then puts it in place: a crash leaves the old one or the new one.
fn write_json(file: &Path, v: &Value) -> std::io::Result<()> {
    let tmp = file.with_extension(TMP);
    let put = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(v.to_string().as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, file)
    })();
    if put.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    put
}

/// False: the file is still there.
fn remove(file: &Path) -> bool {
    match fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            log::warn!("{} could not be removed: {e}", file.display());
            false
        }
        _ => true,
    }
}

#[cfg(test)]
#[path = "forget_test.rs"]
mod tests;
