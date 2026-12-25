//! fb-store: the browser's own records in one SQLite file, `browser.db` in the profile (spec section 6).
//! WebView2 has no history and no bookmarks API, so the app keeps them itself.
//!
//! - [`schema`]: the tables and the forward-only migrations, counted by SQLite's `user_version`.
//! - [`Store`]: one connection, WAL mode, every call a short statement. History (`history.rs`), bookmarks
//!   (`bookmarks.rs`) and the address bar's suggestions (`rank.rs` ranks them).
//! - Downloads (`downloads.rs`): one [`DownloadRow`] per download, written at its start and at each change of
//!   state, so the downloads list comes back after a restart.
//! - [`Bookmarks`]: the bookmark tree in memory (folders one level deep). The app keeps this copy, so the star
//!   and the sidebar never wait on the file; each change gives the [`Write`]s that put it on disk.
//! - [`backup`]: the copies of the file in `<profile>\backups`. [`forget`]: a delete reaches them.
//! - [`Db`]: the worker thread that owns the store. Every write and every read goes through it, in order, so
//!   the window (and a page load) never waits on the file: a write is queued, a read answers through a call
//!   back.
//!
//! Text is capped when it goes in ([`URL_MAX`], [`TITLE_MAX`]) and again when it comes out, so a damaged file
//! can never make a read allocate more than the caps.

pub mod backup;
mod bookmarks;
mod downloads;
pub mod forget;
mod history;
pub mod icons;
mod permissions;
mod rank;
pub mod schema;
mod store;
mod worker;

pub use bookmarks::{Bookmark, BookmarkError, BookmarkImport, Bookmarks, ImportBookmark};
pub use downloads::{DOWNLOADS_MAX, DownloadRow, PATH_MAX};
pub use history::{HistoryEntry, ImportVisit, merge_visits, words_of};
pub use icons::{Icon, IconStore};
pub use permissions::PermissionRow;
pub use rank::{Suggestion, score};
pub use store::{OpenError, Store};
pub use worker::{Db, Reply};

/// The longest address kept (in characters). A longer one is not recorded.
pub const URL_MAX: usize = 8192;
/// The longest title kept (in characters). A longer one is cut.
pub const TITLE_MAX: usize = 1024;
/// The most words a search uses; more are ignored.
pub const WORDS_MAX: usize = 8;
/// The longest search text read (in characters).
pub const QUERY_MAX: usize = 512;

/// A change to the store. Writes are applied in the order they are sent.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// A page was visited at `time` (ms since the Unix epoch). Its title is kept as the address's title.
    Visit {
        url: String,
        title: String,
        time: i64,
    },
    /// The page at `url` changed its title (after the visit was recorded).
    Title { url: String, title: String },
    /// A batch of addresses from another browser, applied all or none ([`ImportVisit`]). One row per address:
    /// its count and last visit are kept as given, never added to what the store holds.
    ImportVisits(Vec<ImportVisit>),
    /// Every visit of one address.
    DeleteUrl(String),
    /// Every visit in `from..to` (ms since the Unix epoch, `to` not included).
    DeleteRange { from: i64, to: i64 },
    /// Every visit of the addresses at these origins (`https://a.example`, `http://a.example:8080`).
    DeleteSite(Vec<String>),
    /// All history, then a vacuum so the file shrinks.
    ClearHistory,
    /// A bookmark or a folder, new or changed (by its id).
    PutBookmark(Bookmark),
    /// A bookmark or a folder, with what is inside it.
    RemoveBookmark(i64),
    /// A download, new or changed (by its id).
    PutDownload(DownloadRow),
    /// A download's row (the file stays).
    RemoveDownload(i64),
    /// The rows of the downloads started in `from..to` that have ended (the files stay).
    ClearDownloads { from: i64, to: i64 },
    /// A site's answer for a kind of permission, new or changed (by its origin and kind).
    PutPermission(PermissionRow),
    /// A site's answer, forgotten: the origin and the kind's word.
    RemovePermission { origin: String, kind: String },
}

/// A question to the store.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// Every bookmark and folder.
    Bookmarks,
    /// The history page: the addresses whose title or address hold every word of `text` (all when it is
    /// empty), the newest visit first, at most `limit`.
    History { text: String, limit: usize },
    /// The new tab's tiles: the addresses visited most, the most visited first (a tie: the newest), at most `limit`.
    Visited { limit: usize },
    /// The address bar: history and bookmarks that match `text`, ranked by visits and age at `now`.
    Suggest {
        text: String,
        now: i64,
        limit: usize,
    },
    /// The downloads list, the newest first, at most `limit`.
    Downloads { limit: usize },
    /// Every saved permission answer.
    Permissions,
}

/// The store's answer to a [`Read`].
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Bookmarks(Vec<Bookmark>),
    History(Vec<HistoryEntry>),
    /// The answer to [`Read::Visited`].
    Visited(Vec<HistoryEntry>),
    Suggest(Vec<Suggestion>),
    Downloads(Vec<DownloadRow>),
    Permissions(Vec<PermissionRow>),
    /// The store could not answer (it is not open, or the read failed).
    Failed(String),
}

/// An `http` or `https` address: the only kind the history and the bookmarks keep or open.
pub fn web_address(url: &str) -> bool {
    let head = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    head.starts_with("https://") || head.starts_with("http://")
}

/// `text` cut to at most `max` characters, on a character boundary.
pub fn cap(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_cuts_on_a_character_boundary() {
        assert_eq!(cap("abc", 5), "abc");
        assert_eq!(cap("abc", 2), "ab");
        assert_eq!(cap("åäö", 2), "åä");
        assert_eq!(cap("", 0), "");
        assert_eq!(cap("a", 0), "");
    }
}
