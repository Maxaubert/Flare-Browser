//! The browser's own records as the window sees them: the bookmarks (a copy in memory, so the star and the
//! sidebar never wait on the file), the address bar's suggestions and the history page. Pure: it never
//! touches the store. What it wants done is queued as [`StoreOp`]s that the glue hands to the store's thread
//! (`fb_store::Db`); a read's answer comes back through [`Library::on_answer`] with the token it was sent
//! with, and an answer to an older question (a suggestion for text since typed over) is dropped.

use std::collections::{BTreeSet, HashMap};

use fb_store::{Answer, Bookmark, BookmarkError, Bookmarks, HistoryEntry, Read, Suggestion, Write};

/// How many suggestions the address bar shows at most.
pub const SUGGESTIONS_MAX: usize = 8;
/// How many recent pages the centered bar asks the store for when its field is empty: more than it shows, as the
/// page in front and a page met again under another `#fragment` are left out.
pub const RECENT_ASK: usize = SUGGESTIONS_MAX * 2 + 2;
/// With an empty field and bookmarks to offer, the recent pages leave at least this many rows to the bookmarks.
pub const RECENT_BOOKMARKS_MIN: usize = 2;
/// How many most-visited addresses the new tab asks the store for: more than it shows, as one site's pages count once.
pub const TILES_ASK: usize = 60;
/// The most addresses read to say which sites the history still holds.
const REMAINING_ASK: usize = 50_000;
/// How many tiles the new tab shows at most (look pick 10.3E): the largest of "how many tiles" (4, 8, 12).
pub const TILES_MAX: usize = 12;
/// How many rows the history page shows at most.
pub const HISTORY_ROWS: usize = 300;
/// The newest visits the Shopping searches widget looks through.
pub const SHOP_ROWS: usize = 600;
/// The title a new folder gets.
pub const NEW_FOLDER: &str = "New folder";
/// A page's title is written at most once in this time (ms): a page that animates its title (a ticker, an
/// unread count) must not give a steady stream of commits. The newest one waits and is written after.
pub const TITLE_GAP_MS: i64 = 5_000;

/// The title writes of one address.
#[derive(Clone, Debug, Default, PartialEq)]
struct TitleWrites {
    /// When the last one was written (ms since the Unix epoch).
    written: i64,
    /// The newest title, not written yet.
    pending: Option<String>,
}

/// A tab's steps inside its page (`history.pushState`) count as visits at most once in this time (ms): a page that
/// moves its address as you pan or scroll (a map, a feed) must not flood the history (review of PR 19, 4). The newest
/// step waits and is written after.
pub const STEP_GAP_MS: i64 = 1_000;

/// The step visits of one tab.
#[derive(Clone, Debug, Default, PartialEq)]
struct StepVisits {
    /// When the last one was written (ms since the Unix epoch).
    written: i64,
    /// The newest step not written yet: its address, title and time.
    pending: Option<(String, String, i64)>,
}

/// One thing for the store.
#[derive(Clone, Debug, PartialEq)]
pub enum StoreOp {
    Write(Write),
    /// A read; its answer comes back with `token`.
    Read {
        token: u64,
        read: Read,
    },
}

/// The address bar's suggestion list.
#[derive(Clone, Debug, Default, PartialEq)]
struct Suggest {
    /// The text the list is for.
    text: String,
    /// The question asked for it.
    token: u64,
    /// The store's answer as it came, and the rows shown from it (without the records an open tab's row offers).
    answer: Vec<Suggestion>,
    items: Vec<Suggestion>,
    /// Open tabs whose title or address holds every typed word ("Switch to tab", the centered bar only, PR 13):
    /// they come first in the list, before the records.
    tabs: Vec<TabHit>,
    /// The row picked by the arrow keys (the tabs' rows first, then the records').
    selected: Option<usize>,
    /// The centered bar's field is empty (Max, 2026-12-11: "I just see an empty search bar"): the list shows the
    /// recent pages, then the bookmarks. Holds the page in front, which is left out.
    recent: Option<String>,
    /// The store's answer for the recent pages came (until then the list waits, so the rows do not jump).
    answered: bool,
    /// How many of `items` are recent pages (the bookmarks follow).
    recent_n: usize,
    /// The last edit made the text longer (typed or pasted, not a Backspace or Delete): only then is the rest of
    /// an address filled in after it.
    grew: bool,
}

impl Suggest {
    /// A record whose page an open tab's row already offers is not listed twice. The rows are made again from the
    /// whole answer each time, so a record left out for a tab comes back when that tab no longer matches.
    fn drop_open_tabs(&mut self) {
        let tabs = &self.tabs;
        self.items = self
            .answer
            .iter()
            .filter(|s| !tabs.iter().any(|t| same_page(&t.url, &s.url)))
            .cloned()
            .collect();
    }
}

/// Two addresses of the same page for the list: equal once a fragment (`#...`) is left off. The store and the tabs
/// both hold the engine's own form of an address (its host already lower case, `/` after a bare host), so nothing
/// else needs to be made alike.
fn same_page(a: &str, b: &str) -> bool {
    fn page(u: &str) -> &str {
        u.split_once('#').map_or(u, |(p, _)| p)
    }
    page(a) == page(b)
}

/// How many open tabs the centered bar's list offers at most (PR 13).
pub const TAB_HITS_MAX: usize = 3;

/// An open tab that matches the typed text: "Switch to tab" (PR 13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabHit {
    pub id: String,
    pub url: String,
    pub title: String,
}

/// What a row of the list leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// An open tab comes to the front.
    Tab(String),
    /// The page in front goes to this address (from the records).
    Url(String),
}

/// The open tabs (`id`, address, title) that hold every word of `text` in their title or address, in the given
/// order, at most [`TAB_HITS_MAX`]. The tab in front (`front`) and blank tabs are left out: switching to them does
/// nothing. No words: none.
pub fn match_tabs<'a>(
    text: &str,
    tabs: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    front: Option<&str>,
    blank: &str,
) -> Vec<TabHit> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    tabs.into_iter()
        .filter(|(id, url, _)| {
            Some(*id) != front && !url.is_empty() && !url.eq_ignore_ascii_case(blank)
        })
        .filter(|(_, url, title)| {
            let (url, title) = (url.to_lowercase(), title.to_lowercase());
            words
                .iter()
                .all(|w| url.contains(w.as_str()) || title.contains(w.as_str()))
        })
        .take(TAB_HITS_MAX)
        .map(|(id, url, title)| TabHit {
            id: id.to_string(),
            url: url.to_string(),
            title: title.to_string(),
        })
        .collect()
}

/// The history page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryPage {
    /// The search text.
    pub query: String,
    token: u64,
    pub entries: Vec<HistoryEntry>,
    /// An answer for the newest search has come.
    pub loaded: bool,
    /// The store could not answer the newest search: why (the page says it).
    pub error: Option<String>,
}

/// One row of the sidebar's bookmarks section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkRow {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub folder: bool,
    /// A folder shows its pages.
    pub open: bool,
    /// Inside a folder.
    pub inner: bool,
}

/// One action of the bookmark menu (a right click on a bookmark row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarkAct {
    OpenNewTab,
    Remove,
    /// Moves a page to the folder (none: the top).
    MoveTo(Option<i64>),
}

impl BookmarkAct {
    /// The name of the icon its menu row shows (`ui/menus.slint`, `MenuGlyph`).
    pub fn glyph(&self) -> &'static str {
        match self {
            BookmarkAct::OpenNewTab => "open-tab",
            BookmarkAct::Remove => "unstar",
            BookmarkAct::MoveTo(None) => "top",
            BookmarkAct::MoveTo(Some(_)) => "folder",
        }
    }
}

#[derive(Debug, Default)]
pub struct Library {
    ops: Vec<StoreOp>,
    next_token: u64,
    /// None until the store's answer came.
    bookmarks: Option<Bookmarks>,
    bookmarks_token: Option<u64>,
    open_folders: BTreeSet<i64>,
    suggest: Suggest,
    history: Option<HistoryPage>,
    /// What the store last said went wrong.
    error: Option<String>,
    /// The title writes per address, kept for [`TITLE_GAP_MS`] after the last.
    titles: HashMap<String, TitleWrites>,
    /// The step visits per tab id, kept for [`STEP_GAP_MS`] after the last.
    steps: HashMap<String, StepVisits>,
    /// Counts the changes to what the window shows of the records (the bookmarks, the suggestions, the
    /// history page), so the glue copies them only when they changed.
    generation: u64,
    /// The new tab's tiles: the question asked, and the store's answer (the most visited first).
    tiles_token: Option<u64>,
    /// The question about the sites left after a delete, and its answer until it is taken.
    remaining_token: Option<u64>,
    remaining: Option<Remaining>,
    /// The question waits behind a delete from the history.
    history_cut: bool,
    tiles: Vec<HistoryEntry>,
    /// The Shopping searches widget's question (the newest visits) and the store's answer, as (address, time).
    shop_token: Option<u64>,
    shop_rows: Vec<(String, i64)>,
    shop_loaded: bool,
}

/// The sites the history still holds: asked after a delete from it, and after a site stopped being kept (a bookmark or a
/// pin gone).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remaining {
    pub hosts: BTreeSet<String>,
    /// The history lost something, and the store said what is left. Only then do the zooms of other sites go: a zoomed
    /// site need not be in the history.
    pub cut: bool,
}

/// One tile of the new tab: a site, shown once, by its most visited address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub url: String,
    pub title: String,
    /// The site's host without a leading `www.`.
    pub host: String,
}

impl Library {
    /// Asks the store for the bookmarks.
    pub fn start(&mut self) {
        let token = self.ask(Read::Bookmarks);
        self.bookmarks_token = Some(token);
    }

    fn ask(&mut self, read: Read) -> u64 {
        self.next_token += 1;
        let token = self.next_token;
        self.ops.push(StoreOp::Read { token, read });
        token
    }

    /// The new tab shows: asks the store for the most visited addresses (the answer replaces the tiles).
    pub fn ask_tiles(&mut self) {
        let token = self.ask(Read::Visited { limit: TILES_ASK });
        self.tiles_token = Some(token);
    }

    /// A Shopping searches widget looks: asks the store for the newest visits (the answer replaces the rows). One
    /// question at a time.
    pub fn ask_shop(&mut self) {
        if self.shop_token.is_some() {
            return;
        }
        let token = self.ask(Read::History {
            text: String::new(),
            limit: SHOP_ROWS,
        });
        self.shop_token = Some(token);
    }

    /// The newest visits the widget looks at (address, time), and whether the store has answered yet.
    pub fn shop_rows(&self) -> (&[(String, i64)], bool) {
        (&self.shop_rows, self.shop_loaded)
    }

    /// The new tab's tiles: the most visited addresses, one per site (the host), at most `count`, leaving out the
    /// hosts in `hidden`. An address that is not an `http` or `https` page is left out (the file is not trusted).
    pub fn tiles(&self, count: usize, hidden: &[String]) -> Vec<Tile> {
        let mut out: Vec<Tile> = Vec::new();
        for e in &self.tiles {
            if out.len() >= count.min(TILES_MAX) {
                break;
            }
            if !crate::shell::recordable(&e.url) {
                continue;
            }
            let host = crate::page_look::host_of(&e.url).to_ascii_lowercase();
            if host.is_empty() || hidden.contains(&host) || out.iter().any(|t| t.host == host) {
                continue;
            }
            out.push(Tile {
                url: e.url.clone(),
                title: e.title.clone(),
                host,
            });
        }
        out
    }

    fn write(&mut self, w: Vec<Write>) {
        self.ops.extend(w.into_iter().map(StoreOp::Write));
    }

    /// What the store is to do now (taken, so each is sent once). A waiting title whose gap has passed at
    /// `now` goes with them.
    pub fn take_ops(&mut self, now: i64) -> Vec<StoreOp> {
        let mut steps = Vec::new();
        self.steps.retain(|_, s| {
            if now.saturating_sub(s.written) < STEP_GAP_MS {
                return true;
            }
            match s.pending.take() {
                Some(step) => {
                    steps.push(step);
                    s.written = now;
                    true
                }
                None => false,
            }
        });
        steps.sort();
        for (url, title, time) in steps {
            self.visit(&url, &title, time);
        }
        let mut due = Vec::new();
        self.titles.retain(|url, t| {
            if now.saturating_sub(t.written) < TITLE_GAP_MS {
                return true;
            }
            match t.pending.take() {
                Some(title) => {
                    due.push((url.clone(), title));
                    t.written = now;
                    true
                }
                None => false,
            }
        });
        due.sort();
        for (url, title) in due {
            self.ops.push(StoreOp::Write(Write::Title { url, title }));
        }
        std::mem::take(&mut self.ops)
    }

    /// The app is ending: every waiting title is queued now.
    pub fn flush_titles(&mut self) {
        let mut steps: Vec<(String, String, i64)> =
            self.steps.drain().filter_map(|(_, s)| s.pending).collect();
        steps.sort();
        for (url, title, time) in steps {
            self.visit(&url, &title, time);
        }
        let mut due: Vec<(String, String)> = self
            .titles
            .drain()
            .filter_map(|(url, t)| t.pending.map(|title| (url, title)))
            .collect();
        due.sort();
        for (url, title) in due {
            self.ops.push(StoreOp::Write(Write::Title { url, title }));
        }
    }

    /// Changes with what the window shows of the records.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// The store's answer to the question `token`. True when what the window shows changed.
    pub fn on_answer(&mut self, token: u64, answer: Answer) -> bool {
        let changed = self.answer(token, answer);
        if changed {
            self.changed();
        }
        changed
    }

    fn answer(&mut self, token: u64, answer: Answer) -> bool {
        match answer {
            Answer::Failed(why) => {
                log::warn!("the store could not answer: {why}");
                self.error = Some(why);
                // No recent pages: the bookmarks alone.
                if self.suggest.recent.is_some() && self.suggest.token == token {
                    self.suggest.answered = true;
                    self.fill_recent();
                }
                // The question it failed is answered with nothing: the history page shows the error, not a blank
                // that waits for good (audit 2026-12-07, finding 17).
                if let Some(h) = self.history.as_mut()
                    && h.token == token
                {
                    h.entries.clear();
                    h.loaded = true;
                    h.error = self.error.clone();
                }
                if self.bookmarks_token == Some(token) {
                    self.bookmarks_token = None;
                }
                if self.tiles_token == Some(token) {
                    self.tiles_token = None;
                }
                // Which sites are left is unknown after a delete: fail closed, no saved icon stays for history's sake.
                if self.remaining_token == Some(token) {
                    self.remaining_token = None;
                    self.set_remaining(BTreeSet::new(), false);
                }
                if self.shop_token == Some(token) {
                    self.shop_token = None;
                    self.shop_loaded = true;
                }
                true
            }
            Answer::History(entries) if self.shop_token == Some(token) => {
                self.shop_token = None;
                self.shop_loaded = true;
                self.shop_rows = entries.into_iter().map(|e| (e.url, e.last_visit)).collect();
                true
            }
            Answer::Visited(rows) if self.remaining_token == Some(token) => {
                self.remaining_token = None;
                let hosts = rows.iter().map(|r| crate::page_look::host_of(&r.url));
                self.set_remaining(hosts.collect(), true);
                true
            }
            Answer::Visited(rows) if self.tiles_token == Some(token) => {
                self.tiles_token = None;
                self.tiles = rows;
                true
            }
            Answer::Bookmarks(list) if self.bookmarks_token == Some(token) => {
                self.bookmarks_token = None;
                // A row the tree lifts to the top is lifted in the file too.
                let (tree, repairs) = Bookmarks::load(list);
                self.write(repairs);
                self.bookmarks = Some(tree);
                self.fill_recent();
                true
            }
            Answer::History(entries)
                if self.suggest.recent.is_some() && self.suggest.token == token =>
            {
                self.suggest.answer = entries
                    .into_iter()
                    .map(|e| Suggestion {
                        url: e.url,
                        title: e.title,
                        visits: e.visits,
                        bookmarked: false,
                        score: 0.0,
                    })
                    .collect();
                self.suggest.answered = true;
                self.suggest.selected = None;
                self.fill_recent();
                true
            }
            Answer::Suggest(items)
                if self.suggest.token == token && !self.suggest.text.is_empty() =>
            {
                self.suggest.answer = items;
                self.suggest.selected = None;
                self.suggest.drop_open_tabs();
                true
            }
            Answer::History(entries) => match &mut self.history {
                Some(h) if h.token == token => {
                    h.entries = entries;
                    h.loaded = true;
                    h.error = None;
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The store could not give the bookmarks (the question failed, none came): why.
    pub fn bookmarks_error(&self) -> Option<&str> {
        if self.bookmarks.is_none() && self.bookmarks_token.is_none() {
            self.error.as_deref()
        } else {
            None
        }
    }

    // ---- history ----

    /// A page was visited at `now` (ms since the Unix epoch).
    pub fn visit(&mut self, url: &str, title: &str, now: i64) {
        // The visit writes the title it has: an older one waiting must not overwrite it.
        self.titles.remove(url);
        self.write(vec![Write::Visit {
            url: url.to_string(),
            title: title.to_string(),
            time: now,
        }]);
    }

    /// A step inside the page of tab `tab` to `url` at `now` is a visit. The first is written at once; later ones of
    /// the tab at most once per [`STEP_GAP_MS`] (the newest waits, see [`Library::take_ops`]).
    pub fn step_visit(&mut self, tab: &str, url: &str, title: &str, now: i64) {
        match self.steps.get_mut(tab) {
            Some(s) if now.saturating_sub(s.written) < STEP_GAP_MS => {
                s.pending = Some((url.to_string(), title.to_string(), now));
            }
            _ => {
                self.steps.insert(
                    tab.to_string(),
                    StepVisits {
                        written: now,
                        pending: None,
                    },
                );
                self.visit(url, title, now);
            }
        }
    }

    /// A visited page changed its title at `now`. The first change is written at once; later ones at most
    /// once per [`TITLE_GAP_MS`] (the newest waits, see [`Library::take_ops`]).
    pub fn title(&mut self, url: &str, title: &str, now: i64) {
        // A step visit of that address still waiting is written with the new title.
        for s in self.steps.values_mut() {
            if let Some((u, t, _)) = &mut s.pending
                && u == url
            {
                title.clone_into(t);
            }
        }
        match self.titles.get_mut(url) {
            Some(t) if now.saturating_sub(t.written) < TITLE_GAP_MS => {
                t.pending = Some(title.to_string());
            }
            _ => {
                self.titles.insert(
                    url.to_string(),
                    TitleWrites {
                        written: now,
                        pending: None,
                    },
                );
                self.write(vec![Write::Title {
                    url: url.to_string(),
                    title: title.to_string(),
                }]);
            }
        }
    }

    pub fn history(&self) -> Option<&HistoryPage> {
        self.history.as_ref()
    }

    pub fn history_open(&self) -> bool {
        self.history.is_some()
    }

    /// Opens the history page with every address, newest first.
    pub fn open_history(&mut self) {
        self.changed();
        let token = self.ask(Read::History {
            text: String::new(),
            limit: HISTORY_ROWS,
        });
        self.history = Some(HistoryPage {
            token,
            ..HistoryPage::default()
        });
    }

    pub fn close_history(&mut self) {
        self.changed();
        self.history = None;
    }

    /// The history page's search text changed.
    pub fn search_history(&mut self, text: &str) {
        self.changed();
        if self.history.is_none() {
            return;
        }
        let token = self.ask(Read::History {
            text: text.to_string(),
            limit: HISTORY_ROWS,
        });
        if let Some(h) = &mut self.history {
            h.query = text.to_string();
            h.token = token;
            h.loaded = false;
        }
    }

    /// Asks again for the page's rows (after a delete).
    fn refresh_history(&mut self) {
        if let Some(q) = self.history.as_ref().map(|h| h.query.clone()) {
            self.search_history(&q);
        }
    }

    /// Deletes the history page's row at `index` (the address and all its visits).
    pub fn delete_history_row(&mut self, index: usize) -> bool {
        self.changed();
        let Some(url) = self
            .history
            .as_ref()
            .and_then(|h| h.entries.get(index))
            .map(|e| e.url.clone())
        else {
            return false;
        };
        if let Some(h) = &mut self.history {
            h.entries.remove(index);
        }
        self.write(vec![Write::DeleteUrl(url)]);
        self.refresh_history();
        self.history_cut = true;
        self.ask_remaining();
        true
    }

    /// Forgets the pages of `site`: their visits, and what waits to be written of them.
    pub fn forget_site(&mut self, site: &fb_web::site::Site) {
        self.changed();
        for s in self.steps.values_mut() {
            s.pending.take_if(|(url, ..)| site.holds(url));
        }
        self.titles.retain(|url, _| !site.holds(url));
        self.tiles.retain(|e| !site.holds(&e.url));
        self.shop_rows.retain(|(url, _)| !site.holds(url));
        self.write(vec![Write::DeleteSite(site.origins().to_vec())]);
        self.refresh_history();
        self.ask_remaining();
    }

    /// A delete takes the steps that wait too: they are of the last second.
    fn drop_steps(&mut self) {
        for s in self.steps.values_mut() {
            s.pending = None;
        }
    }

    /// Deletes the visits in `from..to` (ms since the Unix epoch).
    pub fn delete_range(&mut self, from: i64, to: i64) {
        self.changed();
        self.drop_steps();
        self.write(vec![Write::DeleteRange { from, to }]);
        self.refresh_history();
        self.history_cut = true;
        self.ask_remaining();
    }

    /// Asks which sites the history still holds (after a delete, in order behind it), so the saved icons of the
    /// others can go.
    pub fn ask_remaining(&mut self) {
        let token = self.ask(Read::Visited {
            limit: REMAINING_ASK,
        });
        self.remaining_token = Some(token);
    }

    /// What the history holds, once after each answer.
    pub fn take_remaining(&mut self) -> Option<Remaining> {
        self.remaining.take()
    }

    /// The answer to [`Library::ask_remaining`] (`known`: the store could say). One nobody took yet counts on.
    fn set_remaining(&mut self, hosts: BTreeSet<String>, known: bool) {
        let cut = std::mem::take(&mut self.history_cut);
        let before = self.remaining.take().is_some_and(|r| r.cut);
        self.remaining = Some(Remaining {
            hosts,
            cut: known && (cut || before),
        });
    }

    /// Deletes all history.
    pub fn clear_history(&mut self) {
        self.drop_steps();
        self.changed();
        if let Some(h) = &mut self.history {
            h.entries.clear();
        }
        self.write(vec![Write::ClearHistory]);
        self.refresh_history();
        // Nothing is left to ask about: the icons go now, without waiting for the store.
        self.remaining_token = None;
        self.history_cut = true;
        self.set_remaining(BTreeSet::new(), true);
    }

    /// The address of the history page's row at `index`.
    pub fn history_url(&self, index: usize) -> Option<String> {
        self.history
            .as_ref()
            .and_then(|h| h.entries.get(index))
            .map(|e| e.url.clone())
    }

    // ---- suggestions ----

    /// The address field's text changed while it holds the keys: the store is asked for suggestions. Empty
    /// text closes the list.
    pub fn typed(&mut self, text: &str, now: i64) {
        if text.trim().is_empty() {
            self.end_suggest();
            return;
        }
        if text == self.suggest.text && self.suggest.recent.is_none() {
            // The same text again: the filled-in rest was taken away (Backspace), so it is not offered again.
            if self.suggest.grew {
                self.suggest.grew = false;
                self.changed();
            }
            return;
        }
        let grew = text.len() > self.suggest.text.len();
        // From the recent pages to matches: the recent rows go at once (they do not match the text).
        if self.suggest.recent.take().is_some() {
            self.suggest = Suggest::default();
        }
        let token = self.ask(Read::Suggest {
            text: text.to_string(),
            now,
            limit: SUGGESTIONS_MAX,
        });
        self.suggest.text = text.to_string();
        self.suggest.grew = grew;
        self.suggest.token = token;
        // The row picked was for the old text: Enter now opens what was typed, not that row.
        self.suggest.selected = None;
        self.changed();
    }

    /// The centered bar's field is empty: the list asks for the recent pages, newest first, and shows them with the
    /// bookmarks after them once the store answers. `front` is the page in front, left out of both.
    pub fn recent(&mut self, front: &str) {
        if self.suggest.recent.as_deref() == Some(front) {
            return;
        }
        let token = self.ask(Read::History {
            text: String::new(),
            limit: RECENT_ASK,
        });
        self.suggest = Suggest {
            token,
            recent: Some(front.to_string()),
            ..Suggest::default()
        };
        self.changed();
    }

    /// The rows of the empty field's list from the store's recent pages and the bookmarks in memory: the recent pages
    /// (one row per page, not the page in front) first, then the bookmarks not among them, [`SUGGESTIONS_MAX`] rows
    /// in all, at least [`RECENT_BOOKMARKS_MIN`] of them bookmarks when there are some.
    fn fill_recent(&mut self) {
        let Some(front) = self.suggest.recent.as_deref() else {
            return;
        };
        if !self.suggest.answered {
            return;
        }
        let marked = |url: &str| {
            self.bookmarks
                .as_ref()
                .is_some_and(|b| b.is_bookmarked(url))
        };
        let mut recent: Vec<Suggestion> = Vec::new();
        for s in &self.suggest.answer {
            if same_page(&s.url, front) || recent.iter().any(|r| same_page(&r.url, &s.url)) {
                continue;
            }
            let mut s = s.clone();
            s.bookmarked = marked(&s.url);
            recent.push(s);
        }
        // The bookmarked pages in the sidebar's order (a folder's pages where the folder is).
        let mut marks: Vec<Suggestion> = Vec::new();
        if let Some(b) = &self.bookmarks {
            for top in b.children(None) {
                let pages = if top.folder {
                    b.children(Some(top.id))
                } else {
                    vec![top]
                };
                for p in pages.into_iter().filter(|p| !p.folder) {
                    if same_page(&p.url, front) || marks.iter().any(|m| same_page(&m.url, &p.url)) {
                        continue;
                    }
                    marks.push(Suggestion {
                        url: p.url.clone(),
                        title: p.title.clone(),
                        visits: 0,
                        bookmarked: true,
                        score: 0.0,
                    });
                }
            }
        }
        let shown = |r: &[Suggestion], url: &str| r.iter().any(|s| same_page(&s.url, url));
        let cap = SUGGESTIONS_MAX - RECENT_BOOKMARKS_MIN;
        let room_for_marks = marks
            .iter()
            .any(|m| !shown(&recent[..recent.len().min(cap)], &m.url));
        recent.truncate(if room_for_marks { cap } else { SUGGESTIONS_MAX });
        marks.retain(|m| !shown(&recent, &m.url));
        marks.truncate(SUGGESTIONS_MAX - recent.len());
        self.suggest.recent_n = recent.len();
        recent.extend(marks);
        // The row the arrows picked stays picked where it moved to, or none when it left the list (the bookmarks
        // came after the recent pages and took their room), so Enter never opens another page than the one marked.
        let picked = self
            .suggest
            .selected
            .and_then(|i| self.suggest.items.get(i))
            .map(|s| s.url.clone());
        self.suggest.selected = picked.and_then(|u| recent.iter().position(|s| s.url == u));
        self.suggest.items = recent;
    }

    /// The empty field's list shows: how many of its rows are recent pages (the bookmarks follow). None while the
    /// list shows matches for typed text, or no list.
    pub fn recent_rows(&self) -> Option<usize> {
        (self.suggesting() && self.suggest.recent.is_some()).then_some(self.suggest.recent_n)
    }

    /// The list closes (the field let the keys go, Enter, Escape).
    pub fn end_suggest(&mut self) {
        if self.suggest != Suggest::default() {
            self.suggest = Suggest::default();
            self.changed();
        }
    }

    /// The list shows (it has rows for the text typed).
    pub fn suggesting(&self) -> bool {
        !(self.suggest.items.is_empty() && self.suggest.tabs.is_empty())
            && (!self.suggest.text.is_empty() || self.suggest.recent.is_some())
    }

    /// The text the list answers: empty for the recent pages (nothing typed) or no list.
    pub fn suggest_text(&self) -> &str {
        if self.suggesting() && self.suggest.recent.is_none() {
            &self.suggest.text
        } else {
            ""
        }
    }

    /// Inline autofill, shared by the address field and the centered bar: the text typed and the text the field
    /// should hold, the rest of the best matching address selected after what was typed (see `autofill.rs`).
    /// None while the person deletes, picks a row with the arrows, or no address starts with the text.
    pub fn autofill(&self) -> Option<(String, String)> {
        if !self.suggesting()
            || self.suggest.recent.is_some()
            || !self.suggest.grew
            || self.suggest.selected.is_some()
        {
            return None;
        }
        let typed = &self.suggest.text;
        crate::autofill::complete(typed, self.suggest.answer.iter().map(|s| s.url.as_str()))
            .map(|full| (typed.clone(), full))
    }

    /// The records' rows (after the open tabs' rows).
    pub fn suggestions(&self) -> &[Suggestion] {
        if self.suggesting() {
            &self.suggest.items
        } else {
            &[]
        }
    }

    /// The open tabs' rows ("Switch to tab"), first in the list.
    pub fn tab_hits(&self) -> &[TabHit] {
        if self.suggesting() {
            &self.suggest.tabs
        } else {
            &[]
        }
    }

    /// The open tabs that match the text typed now (the centered bar sets them after [`Library::typed`]).
    pub fn set_tab_hits(&mut self, tabs: Vec<TabHit>) {
        if self.suggest.text.is_empty() || self.suggest.tabs == tabs {
            return;
        }
        self.suggest.tabs = tabs;
        self.suggest.selected = None;
        self.suggest.drop_open_tabs();
        self.changed();
    }

    /// The row picked by the arrows, counted over the whole list (the open tabs' rows first).
    pub fn selected(&self) -> Option<usize> {
        self.suggest.selected.filter(|_| self.suggesting())
    }

    /// What the row at `index` of the whole list leads to.
    pub fn pick(&self, index: usize) -> Option<Picked> {
        let tabs = self.tab_hits();
        match tabs.get(index) {
            Some(t) => Some(Picked::Tab(t.id.clone())),
            None => self
                .suggestions()
                .get(index - tabs.len())
                .map(|s| Picked::Url(s.url.clone())),
        }
    }

    /// The arrow keys: the selection moves by `delta` (down is +1); past either end it goes back to the
    /// typed text.
    pub fn move_selection(&mut self, delta: i32) {
        self.changed();
        let n = (self.suggest.tabs.len() + self.suggest.items.len()) as i64;
        if n == 0 {
            return;
        }
        let at = self.suggest.selected.map_or(-1, |s| s as i64) + i64::from(delta);
        self.suggest.selected = if (0..n).contains(&at) {
            Some(at as usize)
        } else if at < -1 {
            Some((n - 1) as usize)
        } else {
            None
        };
    }

    /// The address of the records' row at `index` of the whole list (an open tab's row has none).
    #[cfg(test)]
    pub fn suggestion_url(&self, index: usize) -> Option<String> {
        match self.pick(index) {
            Some(Picked::Url(u)) => Some(u),
            _ => None,
        }
    }

    // ---- bookmarks ----

    pub fn bookmarks(&self) -> Option<&Bookmarks> {
        self.bookmarks.as_ref()
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks
            .as_ref()
            .is_some_and(|b| b.is_bookmarked(url))
    }

    /// The star: bookmarks the page at `url`, or removes its bookmarks. The answer: it is bookmarked now.
    /// Refused (None) before the store's bookmarks came, and for an address that cannot be one.
    pub fn toggle_star(&mut self, url: &str, title: &str) -> Option<bool> {
        self.changed();
        let b = self.bookmarks.as_mut()?;
        if b.is_bookmarked(url) {
            let w = b.remove_url(url);
            self.write(w);
            return Some(false);
        }
        let title = if title.trim().is_empty() { url } else { title };
        match b.add(url, title, None) {
            Ok((_, w)) => {
                self.write(w);
                Some(true)
            }
            Err(e) => {
                log::info!("the page could not be bookmarked: {e}");
                None
            }
        }
    }

    /// A site taken off the new tab page: the bookmarks of the tile's own address and of the site's front page go.
    /// Deeper pages bookmarked on the same site are kept. False when there was none (or the bookmarks have not come).
    pub fn remove_site_bookmarks(&mut self, url: &str) -> bool {
        let host = crate::page_look::host_of(url).to_ascii_lowercase();
        let Some(b) = self.bookmarks.as_mut() else {
            return false;
        };
        let gone: Vec<String> = b
            .all()
            .iter()
            .filter(|m| !m.folder && !host.is_empty() && is_tile_site(&m.url, url, &host))
            .map(|m| m.url.clone())
            .collect();
        if gone.is_empty() {
            return false;
        }
        let writes: Vec<Write> = gone.iter().flat_map(|u| b.remove_url(u)).collect();
        self.write(writes);
        self.changed();
        true
    }

    /// A new folder at the end of the top.
    pub fn add_folder(&mut self) -> Option<i64> {
        self.changed();
        let b = self.bookmarks.as_mut()?;
        let (id, w) = b.add_folder(NEW_FOLDER);
        self.write(w);
        self.open_folders.insert(id);
        Some(id)
    }

    /// Does `act` on the bookmark `id`; the answer is an address to open in a new tab.
    pub fn bookmark_act(
        &mut self,
        id: i64,
        act: &BookmarkAct,
    ) -> Result<Option<String>, BookmarkError> {
        self.changed();
        let b = self.bookmarks.as_mut().ok_or(BookmarkError::Missing)?;
        match act {
            BookmarkAct::OpenNewTab => {
                let m = b.get(id).ok_or(BookmarkError::Missing)?;
                Ok((!m.folder).then(|| m.url.clone()))
            }
            BookmarkAct::Remove => {
                let w = b.remove(id)?;
                self.write(w);
                self.open_folders.remove(&id);
                Ok(None)
            }
            BookmarkAct::MoveTo(parent) => {
                let w = b.move_to(id, *parent)?;
                self.write(w);
                if let Some(p) = parent {
                    self.open_folders.insert(*p);
                }
                Ok(None)
            }
        }
    }

    /// The bookmark menu's actions for `id`, with their labels: open, remove, and a move to each other place.
    pub fn bookmark_menu(&self, id: i64) -> Vec<(BookmarkAct, String)> {
        let Some(b) = self.bookmarks.as_ref() else {
            return Vec::new();
        };
        let Some(m) = b.get(id) else {
            return Vec::new();
        };
        let mut v = Vec::new();
        if !m.folder {
            v.push((BookmarkAct::OpenNewTab, "Open in a new tab".to_string()));
        }
        v.push((
            BookmarkAct::Remove,
            if m.folder {
                "Remove the folder".to_string()
            } else {
                "Remove".to_string()
            },
        ));
        if !m.folder {
            if m.parent.is_some() {
                v.push((BookmarkAct::MoveTo(None), "Move to the top".to_string()));
            }
            for f in b.folders() {
                if Some(f.id) != m.parent {
                    v.push((
                        BookmarkAct::MoveTo(Some(f.id)),
                        format!("Move to {}", folder_name(f)),
                    ));
                }
            }
        }
        v
    }

    /// A click on a folder row: it opens or closes.
    pub fn toggle_folder(&mut self, id: i64) {
        self.changed();
        if !self.open_folders.remove(&id) {
            self.open_folders.insert(id);
        }
    }

    /// The sidebar's bookmark rows: the top in order, an open folder's pages under it.
    pub fn bookmark_rows(&self) -> Vec<BookmarkRow> {
        let Some(b) = self.bookmarks.as_ref() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for m in b.children(None) {
            let open = m.folder && self.open_folders.contains(&m.id);
            rows.push(row_of(m, open, false));
            if open {
                rows.extend(
                    b.children(Some(m.id))
                        .into_iter()
                        .map(|c| row_of(c, false, true)),
                );
            }
        }
        rows
    }
}

fn folder_name(f: &Bookmark) -> &str {
    if f.title.trim().is_empty() {
        NEW_FOLDER
    } else {
        &f.title
    }
}

fn row_of(m: &Bookmark, open: bool, inner: bool) -> BookmarkRow {
    BookmarkRow {
        id: m.id,
        title: if m.title.trim().is_empty() {
            if m.folder {
                NEW_FOLDER.to_string()
            } else {
                m.url.clone()
            }
        } else {
            m.title.clone()
        },
        url: m.url.clone(),
        folder: m.folder,
        open,
        inner,
    }
}

/// The time now (ms since the Unix epoch).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Whether the bookmark at `mark` is the tile at `tile` (whose host is `host`): the same address, or the front page
/// of the same site.
fn is_tile_site(mark: &str, tile: &str, host: &str) -> bool {
    if mark == tile {
        return true;
    }
    if !crate::page_look::host_of(mark).eq_ignore_ascii_case(host) {
        return false;
    }
    let after = mark.split_once("://").map_or("", |(_, r)| r);
    after
        .split_once('/')
        .is_none_or(|(_, path)| path.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded() -> Library {
        let mut l = Library::default();
        l.start();
        let ops = l.take_ops(0);
        let StoreOp::Read { token, .. } = ops[0] else {
            panic!("{ops:?}")
        };
        assert!(l.on_answer(token, Answer::Bookmarks(Vec::new())));
        l
    }

    fn last_read(l: &mut Library) -> (u64, Read) {
        match l.take_ops(0).pop() {
            Some(StoreOp::Read { token, read }) => (token, read),
            other => panic!("{other:?}"),
        }
    }

    fn visited(url: &str, visits: u32) -> HistoryEntry {
        HistoryEntry {
            url: url.into(),
            title: String::new(),
            visits,
            last_visit: 1,
        }
    }

    #[test]
    fn a_tiles_bookmarks_are_its_address_and_the_sites_front_page() {
        let t = "https://a.example/watch?v=1";
        assert!(is_tile_site(t, t, "a.example"));
        assert!(is_tile_site("https://a.example/", t, "a.example"));
        assert!(is_tile_site("https://www.a.example", t, "a.example"));
        assert!(!is_tile_site("https://a.example/watch?v=2", t, "a.example"));
        assert!(!is_tile_site("https://a.example/?q=1", t, "a.example"));
        assert!(!is_tile_site("https://b.example/", t, "a.example"));
    }

    #[test]
    fn the_tiles_are_the_most_visited_sites_one_each_and_only_web_pages() {
        let mut l = loaded();
        l.ask_tiles();
        let (token, read) = last_read(&mut l);
        assert!(matches!(read, Read::Visited { limit } if limit == TILES_ASK));
        // An answer to another question is not taken for them.
        assert!(!l.on_answer(
            token + 1,
            Answer::Visited(vec![visited("https://x.example/", 1)])
        ));
        assert!(l.tiles(8, &[]).is_empty());
        let mut rows = vec![
            visited("https://a.example/one", 9),
            visited("javascript:alert(1)", 8),
            visited("https://www.a.example/two", 7),
            visited("file:///C:/secret.txt", 6),
        ];
        rows.extend((0..12).map(|i| visited(&format!("https://s{i}.example/"), 5)));
        assert!(l.on_answer(token, Answer::Visited(rows)));
        let t = l.tiles(8, &[]);
        assert_eq!(t.len(), 8);
        assert_eq!(t[0].url, "https://a.example/one");
        assert_eq!(t[0].host, "a.example");
        assert_eq!(t[1].host, "s0.example");
        assert!(t.iter().all(|t| t.url.starts_with("https://")));
        // How many: 4, 8 or 12.
        assert_eq!(l.tiles(4, &[]).len(), 4);
        assert_eq!(l.tiles(12, &[]).len(), 12);
        assert_eq!(l.tiles(99, &[]).len(), TILES_MAX);
        // A hidden host is left out and the next site takes its place.
        let hidden = vec!["a.example".to_string(), "s1.example".to_string()];
        let t = l.tiles(4, &hidden);
        assert_eq!(t.len(), 4);
        assert!(t.iter().all(|t| !hidden.contains(&t.host)));
        assert_eq!(t[0].host, "s0.example");
        assert_eq!(t[1].host, "s2.example");
    }

    fn suggestion(url: &str) -> Suggestion {
        Suggestion {
            url: url.into(),
            title: String::new(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        }
    }

    #[test]
    fn the_star_waits_for_the_bookmarks_then_toggles() {
        let mut l = Library::default();
        l.start();
        assert_eq!(l.toggle_star("https://a.example/", "A"), None);
        let mut l = loaded();
        assert_eq!(l.toggle_star("https://a.example/", "A"), Some(true));
        assert!(l.is_bookmarked("https://a.example/"));
        assert!(matches!(
            l.take_ops(0).as_slice(),
            [StoreOp::Write(Write::PutBookmark(_))]
        ));
        assert_eq!(l.toggle_star("https://a.example/", "A"), Some(false));
        assert_eq!(l.take_ops(0), [StoreOp::Write(Write::RemoveBookmark(1))]);
        // A page with no title is bookmarked under its address.
        l.toggle_star("https://b.example/", " ");
        assert_eq!(l.bookmark_rows()[0].title, "https://b.example/");
    }

    #[test]
    fn a_suggestion_for_older_text_is_dropped() {
        let mut l = loaded();
        l.typed("ne", 5);
        let (old, _) = last_read(&mut l);
        l.typed("new", 6);
        let (new, read) = last_read(&mut l);
        assert_eq!(
            read,
            Read::Suggest {
                text: "new".into(),
                now: 6,
                limit: SUGGESTIONS_MAX
            }
        );
        assert!(!l.on_answer(old, Answer::Suggest(vec![suggestion("https://old/")])));
        assert!(!l.suggesting());
        assert!(l.on_answer(new, Answer::Suggest(vec![suggestion("https://n/")])));
        assert!(l.suggesting());
        assert_eq!(l.suggestion_url(0).as_deref(), Some("https://n/"));
        // Cleared text closes the list, and a late answer does not open it again.
        l.typed("", 7);
        assert!(!l.suggesting());
        assert!(!l.on_answer(new, Answer::Suggest(vec![suggestion("https://n/")])));
    }

    #[test]
    fn the_arrows_walk_the_list_and_back_to_the_text() {
        let mut l = loaded();
        l.typed("a", 1);
        let (t, _) = last_read(&mut l);
        l.on_answer(
            t,
            Answer::Suggest(vec![suggestion("https://1/"), suggestion("https://2/")]),
        );
        assert_eq!(l.selected(), None);
        l.move_selection(1);
        assert_eq!(l.selected(), Some(0));
        l.move_selection(1);
        assert_eq!(l.selected(), Some(1));
        l.move_selection(1);
        assert_eq!(l.selected(), None);
        l.move_selection(-1);
        assert_eq!(l.selected(), Some(1));
    }

    #[test]
    fn open_tabs_match_every_word_but_not_the_front_or_a_blank_tab() {
        let tabs = [
            ("t1", "https://news.example/a", "Morning News"),
            ("t2", "about:blank", ""),
            ("t3", "https://docs.example/rust", "The Rust Book"),
            ("t4", "https://news.example/b", "Evening news"),
            ("t5", "https://news.example/c", "Late news"),
            ("t6", "https://news.example/d", "Night news"),
        ];
        let ids = |hits: Vec<TabHit>| hits.into_iter().map(|h| h.id).collect::<Vec<_>>();
        // Every word, in the title or the address, any case; the front tab left out; three at most.
        assert_eq!(
            ids(match_tabs("NEWS example", tabs, Some("t4"), "about:blank")),
            ["t1", "t5", "t6"]
        );
        assert_eq!(
            ids(match_tabs("rust book", tabs, None, "about:blank")),
            ["t3"]
        );
        assert!(match_tabs("rust news", tabs, None, "about:blank").is_empty());
        assert!(match_tabs("blank", tabs, None, "about:blank").is_empty());
        assert!(match_tabs("  ", tabs, None, "about:blank").is_empty());
    }

    #[test]
    fn the_open_tabs_come_first_and_the_selection_counts_over_both() {
        let mut l = loaded();
        l.typed("news", 1);
        let (token, _) = last_read(&mut l);
        let hit = TabHit {
            id: "t2".into(),
            url: "https://news.example/".into(),
            title: "News".into(),
        };
        // The tabs alone already make a list (the store has not answered).
        l.set_tab_hits(vec![hit.clone()]);
        assert!(l.suggesting());
        assert_eq!(l.pick(0), Some(Picked::Tab("t2".into())));
        l.on_answer(token, Answer::Suggest(vec![suggestion("https://n/")]));
        assert_eq!(l.tab_hits(), std::slice::from_ref(&hit));
        // A record at an open tab's address is not listed twice.
        let (token2, _) = {
            l.typed("news x", 2);
            last_read(&mut l)
        };
        l.set_tab_hits(vec![hit.clone()]);
        l.on_answer(
            token2,
            Answer::Suggest(vec![
                suggestion("https://news.example/"),
                suggestion("https://n/"),
            ]),
        );
        assert_eq!(l.suggestions().len(), 1);
        l.move_selection(1);
        l.move_selection(1);
        assert_eq!(l.selected(), Some(1));
        assert_eq!(l.pick(1), Some(Picked::Url("https://n/".into())));
        assert_eq!(l.suggestion_url(0), None);
        assert_eq!(l.pick(2), None);
        // Past the end: back to the typed text.
        l.move_selection(1);
        assert_eq!(l.selected(), None);
        // The list's end takes the tabs too; with no text no tabs are kept.
        l.end_suggest();
        assert!(l.tab_hits().is_empty());
        l.set_tab_hits(vec![TabHit {
            id: "t9".into(),
            url: "https://x/".into(),
            title: String::new(),
        }]);
        assert!(!l.suggesting());
    }

    #[test]
    fn a_record_of_an_open_tabs_page_is_left_out_and_comes_back_when_the_tab_goes() {
        let mut l = loaded();
        l.typed("news", 1);
        let (token, _) = last_read(&mut l);
        let hit = TabHit {
            id: "t2".into(),
            url: "https://news.example/a#top".into(),
            title: "News".into(),
        };
        l.set_tab_hits(vec![hit]);
        l.on_answer(
            token,
            Answer::Suggest(vec![
                suggestion("https://news.example/a"),
                suggestion("https://news.example/a#more"),
                suggestion("https://news.example/b"),
            ]),
        );
        // Only the fragment differs: the same page, listed once (as the tab's row).
        assert_eq!(
            l.suggestions()
                .iter()
                .map(|s| s.url.as_str())
                .collect::<Vec<_>>(),
            ["https://news.example/b"]
        );
        // The tab no longer matches (no new answer comes): its page's records are listed again.
        l.set_tab_hits(Vec::new());
        assert_eq!(l.suggestions().len(), 3);
        assert!(same_page("https://x/#a", "https://x/"));
        assert!(!same_page("https://x/a", "https://x/b"));
    }

    #[test]
    fn typing_more_drops_the_row_the_arrows_picked() {
        let mut l = loaded();
        l.typed("a", 1);
        let (t, _) = last_read(&mut l);
        l.on_answer(
            t,
            Answer::Suggest(vec![suggestion("https://1/"), suggestion("https://2/")]),
        );
        l.move_selection(1);
        assert_eq!(l.selected(), Some(0));
        // One more letter, and Enter before the new answer: no row is picked, so the typed text opens.
        l.typed("ab", 2);
        assert_eq!(l.selected(), None);
        assert!(l.suggesting());
    }

    #[test]
    fn a_title_that_keeps_changing_is_written_once_per_gap() {
        let mut l = loaded();
        let titles = |ops: Vec<StoreOp>| -> Vec<String> {
            ops.into_iter()
                .filter_map(|o| match o {
                    StoreOp::Write(Write::Title { title, .. }) => Some(title),
                    _ => None,
                })
                .collect()
        };
        let url = "https://a.example/";
        // The first change is written at once.
        l.title(url, "(1) inbox", 1_000);
        assert_eq!(titles(l.take_ops(1_000)), ["(1) inbox"]);
        // A ticker: many changes within the gap, none written yet.
        for i in 2..50 {
            l.title(url, &format!("({i}) inbox"), 1_000 + i * 50);
        }
        assert!(titles(l.take_ops(3_000)).is_empty());
        // After the gap only the newest one is written.
        assert_eq!(titles(l.take_ops(1_000 + TITLE_GAP_MS)), ["(49) inbox"]);
        assert!(titles(l.take_ops(20_000)).is_empty());
        // A quiet address is forgotten: its next change is written at once.
        l.title(url, "read", 30_000);
        assert_eq!(titles(l.take_ops(30_000)), ["read"]);
        // One waiting at the end of the app is written then.
        l.title(url, "last", 30_100);
        assert!(titles(l.take_ops(30_100)).is_empty());
        l.flush_titles();
        assert_eq!(titles(l.take_ops(30_100)), ["last"]);
        // A visit writes its own title: an older one waiting is dropped.
        l.title(url, "x", 40_000);
        l.title(url, "y", 40_100);
        l.visit(url, "z", 40_200);
        let ops = l.take_ops(60_000);
        assert_eq!(titles(ops.clone()), ["x"]);
        assert!(matches!(
            ops.last(),
            Some(StoreOp::Write(Write::Visit { .. }))
        ));
    }

    #[test]
    fn autofill_waits_for_the_answer_and_stops_when_the_person_deletes() {
        let mut l = loaded();
        l.typed("exa", 1);
        assert_eq!(l.autofill(), None, "no answer yet");
        let (token, _) = last_read(&mut l);
        let sug = Suggestion {
            url: "https://www.example.com/x".into(),
            title: String::new(),
            visits: 2,
            bookmarked: false,
            score: 1.0,
        };
        assert!(l.on_answer(token, Answer::Suggest(vec![sug])));
        assert_eq!(l.autofill(), Some(("exa".into(), "example.com".into())));
        let g = l.generation();
        // Backspace on the filled rest: the same text again.
        l.typed("exa", 2);
        assert_eq!(l.autofill(), None);
        assert_ne!(l.generation(), g, "the window is told");
        // One letter shorter is a deletion too.
        l.typed("ex", 3);
        assert_eq!(l.autofill(), None);
    }

    #[test]
    fn the_generation_moves_with_what_the_window_shows() {
        let mut l = loaded();
        let g = l.generation();
        l.visit("https://a.example/", "A", 1);
        l.title("https://a.example/", "B", 2);
        l.take_ops(3);
        assert_eq!(l.generation(), g, "writes alone show nothing new");
        l.typed("a", 4);
        assert_ne!(l.generation(), g);
        let g = l.generation();
        l.toggle_star("https://a.example/", "A");
        assert_ne!(l.generation(), g);
        let g = l.generation();
        l.open_history();
        assert_ne!(l.generation(), g);
    }

    #[test]
    fn a_lifted_bookmark_is_written_back_when_the_bookmarks_come() {
        let mut l = Library::default();
        l.start();
        let ops = l.take_ops(0);
        let StoreOp::Read { token, .. } = ops[0] else {
            panic!("{ops:?}")
        };
        let row = Bookmark {
            id: 2,
            parent: Some(9),
            folder: false,
            url: "https://a.example/".into(),
            title: "A".into(),
            position: 0,
        };
        assert!(l.on_answer(token, Answer::Bookmarks(vec![row.clone()])));
        assert_eq!(
            l.take_ops(0),
            [StoreOp::Write(Write::PutBookmark(Bookmark {
                parent: None,
                ..row
            }))]
        );
    }

    #[test]
    fn after_a_delete_saved_icons_go_even_when_the_store_cannot_say_what_is_left() {
        let mut l = Library::default();
        l.delete_range(0, 1);
        let (token, _) = last_read(&mut l);
        assert!(l.take_remaining().is_none(), "the answer is not in yet");
        assert!(l.on_answer(token, Answer::Failed("disk full".into())));
        // The zooms stay: nobody knows that their sites are gone.
        assert_eq!(l.take_remaining(), Some(Default::default()));
        // All of it cleared: nothing to wait for.
        l.clear_history();
        let none_left = Remaining {
            cut: true,
            ..Remaining::default()
        };
        assert_eq!(l.take_remaining(), Some(none_left));
        // A delete whose question another one replaces still counts.
        l.delete_range(0, 1);
        l.ask_remaining();
        let (token, _) = last_read(&mut l);
        assert!(l.on_answer(token, Answer::Visited(Vec::new())));
        assert!(l.take_remaining().is_some_and(|r| r.cut));
        l.ask_remaining();
        let (token, _) = last_read(&mut l);
        assert!(l.on_answer(token, Answer::Visited(Vec::new())));
        assert!(l.take_remaining().is_some_and(|r| !r.cut));
    }

    /// Audit 2026-12-07, finding 17: a store that cannot open answers every read with `Failed`. The history page is
    /// then loaded with the error (not blank for good), and the bookmarks say they failed instead of waiting.
    #[test]
    fn a_failed_store_answer_ends_the_waits_and_says_why() {
        let mut l = Library::default();
        l.start();
        let (bt, _) = last_read(&mut l);
        assert!(l.bookmarks_error().is_none(), "still waiting");
        assert!(l.on_answer(bt, Answer::Failed("no database".into())));
        assert!(l.bookmarks().is_none());
        assert_eq!(l.bookmarks_error(), Some("no database"));
        l.open_history();
        let (ht, _) = last_read(&mut l);
        assert!(!l.history().unwrap().loaded);
        assert!(l.on_answer(ht, Answer::Failed("no database".into())));
        let h = l.history().unwrap();
        assert!(h.loaded && h.entries.is_empty());
        assert_eq!(h.error.as_deref(), Some("no database"));
        // A later good answer clears the page's error.
        l.search_history("a");
        let (ht2, _) = last_read(&mut l);
        assert!(l.on_answer(ht2, Answer::History(Vec::new())));
        assert_eq!(l.history().unwrap().error, None);
        // Bookmarks that came are never called failed by a later write's failure.
        let mut ok = loaded();
        assert!(ok.on_answer(99, Answer::Failed("disk full".into())));
        assert!(ok.bookmarks_error().is_none());
    }

    #[test]
    fn the_history_page_asks_again_after_a_delete() {
        let mut l = loaded();
        l.open_history();
        let (t, _) = last_read(&mut l);
        let entry = |u: &str| HistoryEntry {
            url: u.into(),
            title: String::new(),
            visits: 1,
            last_visit: 0,
        };
        assert!(l.on_answer(
            t,
            Answer::History(vec![entry("https://a/"), entry("https://b/")])
        ));
        assert!(l.history().unwrap().loaded);
        assert!(l.delete_history_row(0));
        let ops = l.take_ops(0);
        assert_eq!(
            ops[0],
            StoreOp::Write(Write::DeleteUrl("https://a/".into()))
        );
        assert!(matches!(
            ops[1],
            StoreOp::Read {
                read: Read::History { .. },
                ..
            }
        ));
        assert_eq!(l.history().unwrap().entries.len(), 1);
        assert!(!l.delete_history_row(5));
        l.search_history("x");
        let (_, read) = last_read(&mut l);
        assert_eq!(
            read,
            Read::History {
                text: "x".into(),
                limit: HISTORY_ROWS
            }
        );
        l.clear_history();
        assert_eq!(l.take_ops(0)[0], StoreOp::Write(Write::ClearHistory));
        l.close_history();
        assert!(!l.history_open());
    }

    #[test]
    fn folders_open_and_pages_move_into_them() {
        let mut l = loaded();
        l.toggle_star("https://a.example/", "A");
        let f = l.add_folder().unwrap();
        let rows = l.bookmark_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows[1].folder && rows[1].open);
        let menu = l.bookmark_menu(1);
        assert!(menu.iter().any(|(a, _)| *a == BookmarkAct::MoveTo(Some(f))));
        l.bookmark_act(1, &BookmarkAct::MoveTo(Some(f))).unwrap();
        let rows = l.bookmark_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].folder);
        assert!(rows[1].inner);
        l.toggle_folder(f);
        assert_eq!(l.bookmark_rows().len(), 1);
        // A folder's menu has no move: folders stay at the top.
        assert!(
            l.bookmark_menu(f)
                .iter()
                .all(|(a, _)| !matches!(a, BookmarkAct::MoveTo(_)))
        );
        assert_eq!(
            l.bookmark_act(1, &BookmarkAct::OpenNewTab)
                .unwrap()
                .as_deref(),
            Some("https://a.example/")
        );
        l.bookmark_act(f, &BookmarkAct::Remove).unwrap();
        assert!(l.bookmark_rows().is_empty());
    }

    fn entry(url: &str, at: i64) -> HistoryEntry {
        HistoryEntry {
            url: url.into(),
            title: format!("T {url}"),
            visits: 1,
            last_visit: at,
        }
    }

    fn urls(l: &Library) -> Vec<String> {
        l.suggestions().iter().map(|s| s.url.clone()).collect()
    }

    #[test]
    fn an_empty_field_lists_the_recent_pages_then_the_bookmarks() {
        let mut l = loaded();
        l.toggle_star("https://mark.example/", "Mark");
        l.toggle_star("https://b.example/", "B");
        l.take_ops(0);
        l.recent("https://front.example/");
        let (token, read) = last_read(&mut l);
        assert_eq!(
            read,
            Read::History {
                text: String::new(),
                limit: RECENT_ASK
            }
        );
        // Nothing shows until the store answers (the rows do not jump).
        assert!(!l.suggesting());
        assert!(l.on_answer(
            token,
            Answer::History(vec![
                entry("https://front.example/", 9),
                entry("https://a.example/", 8),
                entry("https://a.example/#part", 7),
                entry("https://b.example/", 6),
            ])
        ));
        // Newest first, one row per page, not the page in front; then the bookmarks not listed yet.
        assert_eq!(
            urls(&l),
            [
                "https://a.example/",
                "https://b.example/",
                "https://mark.example/"
            ]
        );
        assert_eq!(l.recent_rows(), Some(2));
        assert!(l.suggestions()[1].bookmarked);
        // The arrows and Enter work on them as on matches.
        l.move_selection(1);
        assert_eq!(l.pick(0), Some(Picked::Url("https://a.example/".into())));
        assert_eq!(l.selected(), Some(0));
        // Typing leaves the recent pages: the matches' question goes out and the recent rows go at once.
        l.typed("x", 1);
        assert!(matches!(last_read(&mut l), (_, Read::Suggest { .. })));
        assert!(!l.suggesting());
        assert_eq!(l.recent_rows(), None);
        // An answer for the old recent question is no longer taken.
        assert!(!l.on_answer(token, Answer::History(vec![entry("https://z.example/", 1)])));
    }

    #[test]
    fn the_recent_pages_leave_room_for_bookmarks() {
        let mut l = loaded();
        l.toggle_star("https://m1.example/", "M1");
        l.toggle_star("https://m2.example/", "M2");
        l.toggle_star("https://m3.example/", "M3");
        l.take_ops(0);
        l.recent("");
        let (token, _) = last_read(&mut l);
        let many: Vec<HistoryEntry> = (0..20)
            .map(|i| entry(&format!("https://h{i}.example/"), 100 - i))
            .collect();
        l.on_answer(token, Answer::History(many.clone()));
        assert_eq!(l.suggestions().len(), SUGGESTIONS_MAX);
        assert_eq!(
            l.recent_rows(),
            Some(SUGGESTIONS_MAX - RECENT_BOOKMARKS_MIN)
        );
        assert_eq!(urls(&l)[SUGGESTIONS_MAX - 1], "https://m2.example/");
        // No bookmarks: the recent pages fill the list.
        let mut l = loaded();
        l.recent("");
        let (token, _) = last_read(&mut l);
        l.on_answer(token, Answer::History(many));
        assert_eq!(l.recent_rows(), Some(SUGGESTIONS_MAX));
    }

    /// Review of PR 54: the bookmarks that come after the recent pages move the rows; the row the arrows picked
    /// follows its page, or the pick is dropped when its page left the list.
    #[test]
    fn late_bookmarks_keep_the_picked_row_on_its_page() {
        let fresh = || {
            let mut l = Library::default();
            l.start();
            let (bookmarks, _) = last_read(&mut l);
            l.recent("");
            let (token, _) = last_read(&mut l);
            let many: Vec<HistoryEntry> = (0..10)
                .map(|i| entry(&format!("https://h{i}.example/"), 100 - i))
                .collect();
            l.on_answer(token, Answer::History(many));
            assert_eq!(l.recent_rows(), Some(SUGGESTIONS_MAX));
            (l, bookmarks)
        };
        let mark = Bookmark {
            id: 1,
            parent: None,
            folder: false,
            url: "https://m.example/".into(),
            title: "M".into(),
            position: 0,
        };
        // The last recent row picked: the bookmarks take its room, so nothing is picked.
        let (mut l, bookmarks) = fresh();
        l.move_selection(-1);
        assert_eq!(l.selected(), Some(SUGGESTIONS_MAX - 1));
        l.on_answer(bookmarks, Answer::Bookmarks(vec![mark.clone()]));
        assert_eq!(
            l.recent_rows(),
            Some(SUGGESTIONS_MAX - RECENT_BOOKMARKS_MIN)
        );
        assert_eq!(l.selected(), None);
        // A row still listed stays picked.
        let (mut l, bookmarks) = fresh();
        l.move_selection(1);
        l.move_selection(1);
        l.on_answer(bookmarks, Answer::Bookmarks(vec![mark]));
        assert_eq!(l.selected(), Some(1));
        assert_eq!(l.pick(1), Some(Picked::Url("https://h1.example/".into())));
    }

    #[test]
    fn a_store_that_fails_still_lists_the_bookmarks() {
        let mut l = loaded();
        l.toggle_star("https://mark.example/", "Mark");
        l.take_ops(0);
        l.recent("https://front.example/");
        let (token, _) = last_read(&mut l);
        l.on_answer(token, Answer::Failed("gone".into()));
        assert_eq!(urls(&l), ["https://mark.example/"]);
        assert_eq!(l.recent_rows(), Some(0));
        // No history and no bookmarks: no list.
        let mut l = loaded();
        l.recent("");
        let (token, _) = last_read(&mut l);
        l.on_answer(token, Answer::History(Vec::new()));
        assert!(!l.suggesting());
        l.end_suggest();
        assert_eq!(l.recent_rows(), None);
    }
}
