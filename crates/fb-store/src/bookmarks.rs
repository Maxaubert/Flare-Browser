//! Bookmarks: pages and folders, folders one level deep (a folder holds pages only, and sits at the top).
//! [`Bookmarks`] is the tree in memory: the app keeps it so the star and the sidebar never wait on the file.
//! Each change answers with the [`Write`]s that put it on disk, in order. The ids are the tree's own (the
//! next free one), so the file and the copy in memory always agree.

use rusqlite::{Connection, params};

use crate::{TITLE_MAX, URL_MAX, Write, cap, web_address};

/// A bookmark or a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub id: i64,
    /// The folder it is in; none at the top.
    pub parent: Option<i64>,
    pub folder: bool,
    /// The page's address (empty for a folder).
    pub url: String,
    pub title: String,
    /// Its place among its siblings (smaller first).
    pub position: i64,
}

/// Why a change to the bookmarks was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarkError {
    /// No bookmark or folder with that id.
    Missing,
    /// The target is not a folder at the top.
    NotAFolder,
    /// A folder cannot go into a folder (one level deep).
    TooDeep,
    /// The address is empty, longer than [`URL_MAX`], or not an `http` or `https` page.
    BadUrl,
}

impl std::fmt::Display for BookmarkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BookmarkError::Missing => "no such bookmark",
            BookmarkError::NotAFolder => "not a folder at the top",
            BookmarkError::TooDeep => "folders go one level deep",
            BookmarkError::BadUrl => "the address is empty, too long or not a web page",
        })
    }
}

/// One page from another browser, for [`Bookmarks::import`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportBookmark {
    pub url: String,
    pub title: String,
    /// The top folder it sits in; empty: at the top.
    pub folder: String,
}

/// What [`Bookmarks::import`] did, as counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BookmarkImport {
    /// Pages put in.
    pub added: usize,
    /// Pages left out because the address was bookmarked already.
    pub merged: usize,
    /// Pages the tree refused (a bad address, or the tree is full).
    pub rejected: usize,
    /// Folders made.
    pub folders_added: usize,
}

/// The bookmark tree in memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

impl Bookmarks {
    /// The tree from what the file holds. A row that breaks the rules (in a folder that is missing, in a
    /// page, or a folder inside a folder) is lifted to the top, so nothing the file holds is lost. A page that
    /// is not an `http` or `https` address is left out (the app never writes one).
    pub fn new(items: Vec<Bookmark>) -> Self {
        Self::load(items).0
    }

    /// [`Bookmarks::new`], with the writes that put the lifted rows at the top in the file too, so the file
    /// and the tree agree (a folder removed later must not take a row the tree shows at the top).
    pub fn load(mut items: Vec<Bookmark>) -> (Self, Vec<Write>) {
        items.retain(|b| b.folder || web_address(&b.url));
        let top_folders: std::collections::BTreeSet<i64> = items
            .iter()
            .filter(|b| b.folder && b.parent.is_none())
            .map(|b| b.id)
            .collect();
        let mut repairs = Vec::new();
        for b in &mut items {
            if let Some(p) = b.parent
                && (b.folder || !top_folders.contains(&p))
            {
                b.parent = None;
                repairs.push(Write::PutBookmark(b.clone()));
            }
        }
        items.sort_by_key(|b| (b.position, b.id));
        (Self { items }, repairs)
    }

    pub fn all(&self) -> &[Bookmark] {
        &self.items
    }

    pub fn get(&self, id: i64) -> Option<&Bookmark> {
        self.items.iter().find(|b| b.id == id)
    }

    /// The page bookmarked at `url` (the first, when there are several).
    pub fn find_url(&self, url: &str) -> Option<&Bookmark> {
        self.items.iter().find(|b| !b.folder && b.url == url)
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.find_url(url).is_some()
    }

    /// The bookmarks and folders in `parent` (none: the top), in order.
    pub fn children(&self, parent: Option<i64>) -> Vec<&Bookmark> {
        let mut v: Vec<&Bookmark> = self.items.iter().filter(|b| b.parent == parent).collect();
        v.sort_by_key(|b| (b.position, b.id));
        v
    }

    /// The folders, in order.
    pub fn folders(&self) -> Vec<&Bookmark> {
        self.children(None)
            .into_iter()
            .filter(|b| b.folder)
            .collect()
    }

    /// The id after the largest; when that is `i64::MAX` (a damaged file), the smallest free one.
    fn next_id(&self) -> i64 {
        let max = self.items.iter().map(|b| b.id).max().unwrap_or(0);
        max.max(0).checked_add(1).unwrap_or_else(|| {
            let used: std::collections::BTreeSet<i64> = self.items.iter().map(|b| b.id).collect();
            (1..).find(|id| !used.contains(id)).unwrap_or(1)
        })
    }

    /// The place after the last one in `parent` (it stays at `i64::MAX` once there: the id then orders).
    fn next_position(&self, parent: Option<i64>) -> i64 {
        self.items
            .iter()
            .filter(|b| b.parent == parent)
            .map(|b| b.position.saturating_add(1))
            .max()
            .unwrap_or(0)
    }

    /// `parent` may hold pages: none (the top) or a folder at the top.
    fn check_folder(&self, parent: Option<i64>) -> Result<(), BookmarkError> {
        match parent {
            None => Ok(()),
            Some(p) => match self.get(p) {
                None => Err(BookmarkError::Missing),
                Some(f) if f.folder && f.parent.is_none() => Ok(()),
                Some(_) => Err(BookmarkError::NotAFolder),
            },
        }
    }

    /// Adds a page at the end of `parent`. The answer is its id and the write.
    pub fn add(
        &mut self,
        url: &str,
        title: &str,
        parent: Option<i64>,
    ) -> Result<(i64, Vec<Write>), BookmarkError> {
        if !web_address(url) || url.chars().count() > URL_MAX {
            return Err(BookmarkError::BadUrl);
        }
        self.check_folder(parent)?;
        let b = Bookmark {
            id: self.next_id(),
            parent,
            folder: false,
            url: url.to_string(),
            title: cap(title, TITLE_MAX).to_string(),
            position: self.next_position(parent),
        };
        let id = b.id;
        self.items.push(b.clone());
        Ok((id, vec![Write::PutBookmark(b)]))
    }

    /// Adds a folder at the end of the top.
    pub fn add_folder(&mut self, title: &str) -> (i64, Vec<Write>) {
        let b = Bookmark {
            id: self.next_id(),
            parent: None,
            folder: true,
            url: String::new(),
            title: cap(title, TITLE_MAX).to_string(),
            position: self.next_position(None),
        };
        let id = b.id;
        self.items.push(b.clone());
        (id, vec![Write::PutBookmark(b)])
    }

    /// Puts a batch of pages from another browser in, through the same `add` and `add_folder` as the star and a new
    /// folder. A page already bookmarked (in the tree, or earlier in the batch) is left as it is: it is merged, never
    /// doubled. A folder is the top folder of that title, made when there is none; an empty folder name is the top.
    /// The answer is what happened and the writes in order.
    pub fn import(&mut self, items: &[ImportBookmark]) -> (BookmarkImport, Vec<Write>) {
        let mut report = BookmarkImport::default();
        let mut writes = Vec::new();
        for it in items {
            if self.find_url(&it.url).is_some() {
                report.merged += 1;
                continue;
            }
            if self.items.len() >= crate::store::BOOKMARKS_MAX {
                report.rejected += 1;
                continue;
            }
            let name = cap(it.folder.trim(), TITLE_MAX);
            let parent = if name.is_empty() {
                None
            } else {
                match self.folders().into_iter().find(|f| f.title == name) {
                    Some(f) => Some(f.id),
                    None => {
                        let (id, w) = self.add_folder(name);
                        writes.extend(w);
                        report.folders_added += 1;
                        Some(id)
                    }
                }
            };
            match self.add(&it.url, &it.title, parent) {
                Ok((_, w)) => {
                    writes.extend(w);
                    report.added += 1;
                }
                Err(_) => report.rejected += 1,
            }
        }
        (report, writes)
    }

    /// Removes a bookmark, or a folder with what is in it.
    pub fn remove(&mut self, id: i64) -> Result<Vec<Write>, BookmarkError> {
        if self.get(id).is_none() {
            return Err(BookmarkError::Missing);
        }
        self.items.retain(|b| b.id != id && b.parent != Some(id));
        Ok(vec![Write::RemoveBookmark(id)])
    }

    /// Removes every page bookmarked at `url` (the star turned off).
    pub fn remove_url(&mut self, url: &str) -> Vec<Write> {
        let ids: Vec<i64> = self
            .items
            .iter()
            .filter(|b| !b.folder && b.url == url)
            .map(|b| b.id)
            .collect();
        self.items.retain(|b| !ids.contains(&b.id));
        ids.into_iter().map(Write::RemoveBookmark).collect()
    }

    /// Moves a page to the end of `parent`. A folder only moves at the top.
    pub fn move_to(&mut self, id: i64, parent: Option<i64>) -> Result<Vec<Write>, BookmarkError> {
        let b = self.get(id).ok_or(BookmarkError::Missing)?;
        if b.folder && parent.is_some() {
            return Err(BookmarkError::TooDeep);
        }
        self.check_folder(parent)?;
        let position = self.next_position(parent);
        let b = self
            .items
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(BookmarkError::Missing)?;
        b.parent = parent;
        b.position = position;
        Ok(vec![Write::PutBookmark(b.clone())])
    }

    /// Renames a bookmark or a folder.
    pub fn rename(&mut self, id: i64, title: &str) -> Result<Vec<Write>, BookmarkError> {
        let b = self
            .items
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or(BookmarkError::Missing)?;
        b.title = cap(title, TITLE_MAX).to_string();
        Ok(vec![Write::PutBookmark(b.clone())])
    }
}

/// The columns a bookmark is read from, in [`bookmark_of`]'s order, with the text capped (audit 2026-12-07, finding
/// 14: one list for every query that reads bookmarks).
fn bookmark_cols() -> String {
    format!(
        "id, parent, folder, substr(url, 1, {URL_MAX}), substr(title, 1, {TITLE_MAX}), position"
    )
}

/// A row of [`bookmark_cols`] as a bookmark.
fn bookmark_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Bookmark> {
    Ok(Bookmark {
        id: r.get(0)?,
        parent: r.get(1)?,
        folder: r.get::<_, i64>(2)? != 0,
        url: r.get(3)?,
        title: r.get(4)?,
        position: r.get(5)?,
    })
}

/// Every bookmark in the file (at most `limit` rows, text capped).
pub(crate) fn load(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<Bookmark>> {
    let mut st = conn.prepare(&format!(
        "SELECT {} FROM bookmarks ORDER BY position, id LIMIT {limit}",
        bookmark_cols()
    ))?;
    let rows = st.query_map([], bookmark_of)?;
    rows.collect()
}

/// Writes a bookmark (new or changed).
pub(crate) fn put(conn: &Connection, b: &Bookmark) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO bookmarks (id, parent, folder, url, title, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET parent = ?2, folder = ?3, url = ?4, title = ?5, position = ?6",
        params![
            b.id,
            b.parent,
            i64::from(b.folder),
            cap(&b.url, URL_MAX),
            cap(&b.title, TITLE_MAX),
            b.position
        ],
    )?;
    Ok(())
}

/// Removes a bookmark (a folder takes what is inside it: the foreign key cascades).
pub(crate) fn remove(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM bookmarks WHERE id = ?1", [id])?;
    Ok(())
}

/// The bookmarks whose title or address hold every word (for the suggestions), at most `limit`.
pub(crate) fn matching(
    conn: &Connection,
    words: &[String],
    limit: usize,
) -> rusqlite::Result<Vec<Bookmark>> {
    let (filter, args) = crate::history::word_filter(words, "url", "title");
    let mut st = conn.prepare(&format!(
        "SELECT {} FROM bookmarks WHERE folder = 0 AND {filter} ORDER BY position, id LIMIT {limit}",
        bookmark_cols()
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(args.iter()), bookmark_of)?;
    // Only web pages are suggested (the app writes no other; a changed file may hold one).
    rows.filter(|b| b.as_ref().map_or(true, |b| web_address(&b.url)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::migrate;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        migrate(&mut c).unwrap();
        crate::history::add_lower(&c).unwrap();
        c
    }

    fn apply(c: &Connection, writes: &[Write]) {
        for w in writes {
            match w {
                Write::PutBookmark(b) => put(c, b).unwrap(),
                Write::RemoveBookmark(id) => remove(c, *id).unwrap(),
                other => panic!("not a bookmark write: {other:?}"),
            }
        }
    }

    /// Finding 14: `load` and `matching` read a bookmark through one column list and one mapper, so every field
    /// (the parent, the folder flag, the capped text, the place) comes back the same from both.
    #[test]
    fn load_and_matching_read_a_bookmark_the_same_way() {
        let c = db();
        let folder = Bookmark {
            id: 1,
            parent: None,
            folder: true,
            url: String::new(),
            title: "F".into(),
            position: 0,
        };
        let page = Bookmark {
            id: 2,
            parent: Some(1),
            folder: false,
            url: format!("https://word.example/{}", "u".repeat(URL_MAX + 50)),
            title: format!("word {}", "t".repeat(TITLE_MAX + 50)),
            position: 7,
        };
        put(&c, &folder).unwrap();
        put(&c, &page).unwrap();
        let loaded = load(&c, 10).unwrap();
        let found = matching(&c, &["word".to_string()], 10).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0], folder);
        assert_eq!(found, vec![loaded[1].clone()]);
        let b = &found[0];
        assert_eq!(
            (b.id, b.parent, b.folder, b.position),
            (2, Some(1), false, 7)
        );
        assert_eq!(b.url.chars().count(), URL_MAX);
        assert_eq!(b.title.chars().count(), TITLE_MAX);
    }

    #[test]
    fn add_star_and_remove_by_address() {
        let mut t = Bookmarks::default();
        let (a, _) = t.add("https://a.example/", "A", None).unwrap();
        let (b, _) = t.add("https://b.example/", "B", None).unwrap();
        assert_eq!((a, b), (1, 2));
        assert!(t.is_bookmarked("https://a.example/"));
        assert_eq!(t.children(None).len(), 2);
        assert_eq!(
            t.remove_url("https://a.example/"),
            [Write::RemoveBookmark(1)]
        );
        assert!(!t.is_bookmarked("https://a.example/"));
        assert_eq!(t.add("", "x", None), Err(BookmarkError::BadUrl));
        assert_eq!(
            t.add("javascript:alert(1)", "x", None),
            Err(BookmarkError::BadUrl)
        );
        assert_eq!(
            t.add("file:///C:/x.txt", "x", None),
            Err(BookmarkError::BadUrl)
        );
    }

    #[test]
    fn ids_and_places_at_the_largest_number_do_not_overflow() {
        let big = |id, position| Bookmark {
            id,
            parent: None,
            folder: false,
            url: format!("https://{id}.example/"),
            title: String::new(),
            position,
        };
        let mut t = Bookmarks::new(vec![big(i64::MAX, i64::MAX), big(1, 0)]);
        let (id, _) = t.add("https://new.example/", "N", None).unwrap();
        assert_eq!(id, 2);
        assert_eq!(t.get(id).unwrap().position, i64::MAX);
        let (f, _) = t.add_folder("F");
        assert_eq!(f, 3);
    }

    #[test]
    fn a_page_that_is_not_a_web_address_is_not_loaded_or_suggested() {
        let c = db();
        for (id, url) in [
            (1, "javascript:alert(1)"),
            (2, "file:///C:/secret.txt"),
            (3, "https://ok.example/"),
        ] {
            put(
                &c,
                &Bookmark {
                    id,
                    parent: None,
                    folder: false,
                    url: url.into(),
                    title: "page".into(),
                    position: id,
                },
            )
            .unwrap();
        }
        let t = Bookmarks::new(load(&c, 1000).unwrap());
        let urls: Vec<&str> = t.all().iter().map(|b| b.url.as_str()).collect();
        assert_eq!(urls, ["https://ok.example/"]);
        let found = matching(&c, &["page".to_string()], 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://ok.example/");
    }

    #[test]
    fn folders_go_one_level_deep() {
        let mut t = Bookmarks::default();
        let (f, _) = t.add_folder("Work");
        let (g, _) = t.add_folder("Play");
        let (p, _) = t.add("https://a.example/", "A", Some(f)).unwrap();
        assert_eq!(t.children(Some(f)).len(), 1);
        // A page is not a folder; a folder never goes into a folder.
        assert_eq!(
            t.add("https://b.example/", "B", Some(p)),
            Err(BookmarkError::NotAFolder)
        );
        assert_eq!(t.move_to(g, Some(f)), Err(BookmarkError::TooDeep));
        assert_eq!(t.move_to(p, Some(99)), Err(BookmarkError::Missing));
        t.move_to(p, Some(g)).unwrap();
        assert_eq!(t.children(Some(g)).len(), 1);
        assert_eq!(t.folders().len(), 2);
        // Removing a folder takes its pages.
        t.remove(g).unwrap();
        assert!(t.get(p).is_none());
        assert_eq!(t.remove(g), Err(BookmarkError::Missing));
    }

    #[test]
    fn the_file_and_the_tree_agree() {
        let c = db();
        let mut t = Bookmarks::default();
        let (f, w) = t.add_folder("Work");
        apply(&c, &w);
        let (_, w) = t.add("https://a.example/", "A", Some(f)).unwrap();
        apply(&c, &w);
        let (b, w) = t.add("https://b.example/", "B", None).unwrap();
        apply(&c, &w);
        apply(&c, &t.rename(b, "Bee").unwrap());
        assert_eq!(Bookmarks::new(load(&c, 1000).unwrap()), t);
        // The folder's removal cascades in the file too.
        apply(&c, &t.remove(f).unwrap());
        let back = Bookmarks::new(load(&c, 1000).unwrap());
        assert_eq!(back, t);
        assert_eq!(back.all().len(), 1);
        assert_eq!(back.all()[0].title, "Bee");
    }

    #[test]
    fn rows_that_break_the_rules_are_lifted_to_the_top() {
        let row = |id, parent, folder| Bookmark {
            id,
            parent,
            folder,
            url: if folder {
                String::new()
            } else {
                format!("https://{id}.example/")
            },
            title: String::new(),
            position: id,
        };
        let t = Bookmarks::new(vec![
            row(1, None, true),
            row(2, Some(1), true),
            row(3, Some(2), false),
            row(4, Some(9), false),
            row(5, Some(1), false),
        ]);
        let parents: Vec<Option<i64>> = t.all().iter().map(|b| b.parent).collect();
        assert_eq!(parents, [None, None, None, None, Some(1)]);
    }

    #[test]
    fn a_lifted_row_is_lifted_in_the_file_too() {
        let c = db();
        let row = |id, parent, folder| Bookmark {
            id,
            parent,
            folder,
            url: if folder {
                String::new()
            } else {
                format!("https://{id}.example/")
            },
            title: String::new(),
            position: id,
        };
        // A folder inside a folder, with a page in it: the file allows it, the tree does not.
        for b in [
            row(1, None, true),
            row(2, Some(1), true),
            row(3, Some(2), false),
        ] {
            put(&c, &b).unwrap();
        }
        let (mut t, repairs) = Bookmarks::load(load(&c, 1000).unwrap());
        assert_eq!(repairs.len(), 2);
        apply(&c, &repairs);
        // The top folder goes; the rows the tree shows at the top stay in the file.
        apply(&c, &t.remove(1).unwrap());
        let back = Bookmarks::new(load(&c, 1000).unwrap());
        assert_eq!(back, t);
        assert_eq!(back.all().len(), 2);
    }

    #[test]
    fn matching_finds_pages_by_word() {
        let c = db();
        let mut t = Bookmarks::default();
        apply(&c, &t.add_folder("Rust").1);
        apply(&c, &t.add("https://docs.rs/", "Rust docs", None).unwrap().1);
        apply(&c, &t.add("https://other/", "Other", None).unwrap().1);
        let found = matching(&c, &["rust".to_string()], 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://docs.rs/");
    }

    fn ib(url: &str, title: &str, folder: &str) -> ImportBookmark {
        ImportBookmark {
            url: url.into(),
            title: title.into(),
            folder: folder.into(),
        }
    }

    #[test]
    fn imported_pages_go_to_the_top_or_into_a_folder_made_for_them() {
        let mut t = Bookmarks::default();
        let (r, w) = t.import(&[
            ib("https://a.example/", "A", ""),
            ib("https://b.example/", "B", "News"),
            ib("https://c.example/", "C", "News"),
            ib("https://d.example/", "D", "Work"),
        ]);
        assert_eq!(
            r,
            BookmarkImport {
                added: 4,
                merged: 0,
                rejected: 0,
                folders_added: 2
            }
        );
        assert_eq!(t.folders().len(), 2);
        let news = t.folders()[0].id;
        assert_eq!(t.children(Some(news)).len(), 2);
        assert_eq!(t.children(None).len(), 3, "A and the two folders");
        // The writes carry the same tree to the file.
        let c = db();
        apply(&c, &w);
        assert_eq!(load(&c, 100).unwrap().len(), 6);
    }

    #[test]
    fn an_imported_page_that_is_bookmarked_already_is_merged_not_doubled() {
        let mut t = Bookmarks::default();
        t.add("https://a.example/", "Mine", None).unwrap();
        let (r, w) = t.import(&[
            ib("https://a.example/", "Theirs", "News"),
            ib("https://b.example/", "B", ""),
            ib("https://b.example/", "B again", "News"),
        ]);
        assert_eq!((r.added, r.merged, r.folders_added), (1, 2, 0));
        assert_eq!(w.len(), 1);
        assert_eq!(t.find_url("https://a.example/").unwrap().title, "Mine");
        // An existing folder of the title is used, not a second one.
        let (f, _) = t.add_folder("News");
        let (r, _) = t.import(&[ib("https://c.example/", "C", "News")]);
        assert_eq!(r.folders_added, 0);
        assert_eq!(t.children(Some(f)).len(), 1);
    }

    #[test]
    fn an_imported_page_with_a_bad_address_is_rejected() {
        let mut t = Bookmarks::default();
        let (r, w) = t.import(&[
            ib("javascript:alert(1)", "x", ""),
            ib("file:///C:/x", "x", ""),
            ib("", "x", ""),
        ]);
        assert_eq!((r.added, r.rejected), (0, 3));
        assert!(w.is_empty());
        assert!(t.all().is_empty());
    }
}
