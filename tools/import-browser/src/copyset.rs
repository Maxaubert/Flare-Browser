//! SQLite files are read from a copy in a temp folder, with their -wal beside them (a running browser keeps recent
//! rows there). The originals are only opened for reading, never written.

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// Copies `src` (and `src-wal`) into `dir` and opens the copy. The copy is the one that is opened read-write, so
/// SQLite can replay the log; the original is untouched. A log that could not be copied does not stop the read: the
/// note beside the connection says that the newest rows may be missing, and the caller shows it.
pub fn open_copy(src: &Path, dir: &Path) -> Result<(Connection, Option<String>), String> {
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("no file name")?;
    let dst: PathBuf = dir.join(name);
    std::fs::copy(src, &dst).map_err(|e| {
        format!(
            "could not copy {name} ({}); the browser may hold it locked",
            e.kind()
        )
    })?;
    let wal = src.with_file_name(format!("{name}-wal"));
    let mut note = None;
    if wal.is_file() {
        if let Err(e) = std::fs::copy(&wal, dir.join(format!("{name}-wal"))) {
            note = Some(format!(
                "could not copy {name}-wal ({}); the newest rows of {name} may be missing",
                e.kind()
            ));
        }
    }
    let conn = Connection::open_with_flags(
        &dst,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("could not open the copy of {name}: {e}"))?;
    Ok((conn, note))
}

/// The newest change time of a file and its -wal, in unix seconds (0 when unknown).
pub fn changed(src: &Path) -> i64 {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let wal = src.with_file_name(format!("{name}-wal"));
    [src, wal.as_path()]
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok()?.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .max()
        .unwrap_or(0)
}
