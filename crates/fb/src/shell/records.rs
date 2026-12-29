//! History, bookmarks, downloads and find.

use super::*;

/// The find bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindBar {
    pub open: bool,
    /// The text searched for.
    pub query: String,
    /// What the engine found for it (None: not answered yet, or nothing searched).
    pub matches: Option<FindMatches>,
    /// Why the find could not run.
    pub error: Option<String>,
}

impl FindBar {
    /// What the bar says beside the field: "2 of 7", "No matches", or nothing.
    pub fn readout(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.error.is_some() {
            return "Find is not available".to_string();
        }
        match self.matches {
            Some(m) if m.count == 0 => "No matches".to_string(),
            Some(m) => format!("{} of {}", m.active.max(1), m.count),
            None => String::new(),
        }
    }

    /// Next and previous may act.
    pub fn can_step(&self) -> bool {
        self.matches.is_some_and(|m| m.count > 0)
    }
}

impl Shell {
    // ---- history, bookmarks and the suggestions ----

    /// What the store is to do now (taken, so each is sent once).
    pub fn take_store_ops(&mut self) -> Vec<StoreOp> {
        let now = (self.clock)();
        // The downloads' ops first: they touch their own table only, so the order between the two is free.
        let mut ops = self.downloads.take_ops();
        ops.extend(self.perms.take_ops());
        ops.extend(self.lib.take_ops(now));
        ops
    }

    /// The app is ending: the titles still waiting for their gap go with the next ops, and the downloads under
    /// way (the engine ends them with the app) are written as interrupted.
    pub fn flush_records(&mut self) {
        self.lib.flush_titles();
        let now = (self.clock)();
        self.downloads.ending(now);
    }

    /// The store's answer to the question `token`. True when what the window shows changed.
    pub fn on_store(&mut self, token: u64, answer: fb_store::Answer) -> bool {
        if token == PERMISSIONS_TOKEN {
            match answer {
                fb_store::Answer::Permissions(rows) => self.perms.on_loaded(Some(rows)),
                other => {
                    log::warn!("the saved permissions could not be read: {other:?}");
                    self.perms.on_loaded(None);
                }
            }
            self.flush_perms();
            return true;
        }
        if token == DOWNLOADS_TOKEN {
            match answer {
                fb_store::Answer::Downloads(rows) => self.downloads.on_loaded(rows),
                other => {
                    log::warn!("the downloads list could not be read: {other:?}");
                    self.downloads.load_failed();
                }
            }
            return true;
        }
        let changed = self.lib.on_answer(token, answer);
        if changed {
            // The suggestions may have come (or gone): the page is covered, or comes back.
            self.follow_overlay(Instant::now());
        }
        changed
    }

    pub fn library(&self) -> &Library {
        &self.lib
    }

    /// The new tab page's Remove: the site's bookmarks go with its tile (`Library::remove_site_bookmarks`).
    pub fn remove_site_bookmarks(&mut self, url: &str) -> bool {
        let gone = self.lib.remove_site_bookmarks(url);
        if gone {
            self.forget_unkept_icons();
        }
        gone
    }

    /// A site stopped being bookmarked, pinned or added: its saved icon goes too, unless the history holds it.
    pub fn forget_unkept_icons(&mut self) {
        self.lib.ask_remaining();
    }

    /// The address the star is for: the page in front's, when it is an `http` or `https` page.
    pub(super) fn star_url(&self) -> Option<String> {
        let p = self.shown_page();
        let url = if p.committed.is_empty() {
            &p.url
        } else {
            &p.committed
        };
        recordable(url).then(|| url.clone())
    }

    /// The star and Ctrl+D: the page in front is bookmarked, or its bookmark removed. The answer: it is
    /// bookmarked now (None: it cannot be, or the bookmarks are not read yet).
    pub fn toggle_star(&mut self) -> Option<bool> {
        let url = self.star_url()?;
        let title = self.shown_page().title.clone();
        let starred = self.lib.toggle_star(&url, &title);
        if starred == Some(false) {
            self.forget_unkept_icons();
        }
        starred
    }

    /// Ctrl+H: the history tab opens, or comes to the front (Max, 2026-12-12).
    pub fn toggle_history(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::History)
    }

    /// The history page's close: its tab closes.
    pub fn close_history(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::History)
    }

    /// Ctrl+Shift+O and the dock's Bookmarks: the bookmarks tab opens, or comes to the front.
    pub fn toggle_bookmarks(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Bookmarks)
    }

    /// The bookmarks page's close: its tab closes.
    pub fn close_bookmarks(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Bookmarks)
    }

    pub fn history_search(&mut self, text: &str) {
        self.lib.search_history(text);
    }

    /// The history page's delete button on the row at `index`.
    pub fn history_delete(&mut self, index: usize) {
        self.lib.delete_history_row(index);
    }

    /// Deletes the last `minutes` of history.
    pub fn history_delete_last(&mut self, minutes: i64) {
        let now = (self.clock)();
        // To a minute ahead: a visit stamped a moment after the click is in the range too.
        self.lib.delete_range(
            now.saturating_sub(minutes.saturating_mul(60_000)),
            now + 60_000,
        );
    }

    pub fn history_clear(&mut self) {
        self.lib.clear_history();
    }

    /// The sites the history still holds, once after each question about them ([`Library::take_remaining`]).
    pub fn take_remaining(&mut self) -> Option<crate::library::Remaining> {
        self.lib.take_remaining()
    }

    /// The sites whose icons stay through a clear whatever the history holds: the bookmarked ones and the pinned
    /// tabs'.
    pub fn kept_hosts(&self) -> BTreeSet<String> {
        let mut hosts = BTreeSet::new();
        if let Some(b) = self.lib.bookmarks() {
            hosts.extend(b.all().iter().map(|m| crate::page_look::host_of(&m.url)));
        }
        let windows = std::iter::once(&self.win).chain(self.parked.values());
        for w in windows.filter(|w| !w.private) {
            for t in w.tabs.all_tabs().filter(|t| t.pinned) {
                if let Some(h) = self.tile_home(&t.id) {
                    hosts.insert(crate::page_look::host_of(&h.url));
                } else if let Some(p) = self.pages.get(&t.id) {
                    hosts.insert(crate::page_look::host_of(&p.url));
                }
            }
        }
        hosts.remove("");
        hosts
    }

    /// A click on the history page's row at `index`: the history tab goes there, as a web tab in its place
    /// (`go_to`).
    pub fn history_open_row(&mut self, index: usize) -> Vec<UiAct> {
        let Some(url) = self.lib.history_url(index) else {
            return Vec::new();
        };
        let Some(url) = from_records(&url) else {
            return Vec::new();
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// A click on the sidebar's bookmark row at `index`: a folder opens or closes, a page opens in the tab in
    /// front.
    pub fn bookmark_click(&mut self, index: usize) -> Vec<UiAct> {
        let Some(row) = self.lib.bookmark_rows().into_iter().nth(index) else {
            return Vec::new();
        };
        if row.folder {
            self.lib.toggle_folder(row.id);
            return Vec::new();
        }
        // The tab in front goes there; a page tab becomes a web tab in its place (`go_to`).
        let Some(url) = from_records(&row.url) else {
            return Vec::new();
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// The bookmarks section's new folder button.
    pub fn add_bookmark_folder(&mut self) {
        self.lib.add_folder();
    }

    /// A right click on the bookmark row at `index`: its menu, over the live page.
    pub fn open_bookmark_menu(&mut self, index: usize) {
        let Some(row) = self.lib.bookmark_rows().into_iter().nth(index) else {
            return;
        };
        self.close_menu();
        self.menu_opens();
        self.win.site_menu = None;
        self.win.bookmark_menu = Some(row.id);
        self.follow_overlay(Instant::now());
    }

    /// The bookmark menu closes, and the toolbar's and a permission icon's menus with it (PR 30): every place that ends the one (a page, a
    /// menu or the centered bar opening) ends the other too.
    pub fn close_bookmark_menu(&mut self) {
        let bookmark = self.win.bookmark_menu.take().is_some();
        let tool = self.win.tool_menu.take().is_some();
        let site = self.win.site_menu.take().is_some();
        if bookmark || tool || site {
            self.follow_overlay(Instant::now());
        }
    }

    /// A row of the bookmark menu: the menu closes, then the row acts.
    pub fn bookmark_menu_pick(&mut self, item: usize) -> Vec<UiAct> {
        let Some(id) = self.win.bookmark_menu else {
            return Vec::new();
        };
        let act = self
            .lib
            .bookmark_menu(id)
            .into_iter()
            .nth(item)
            .map(|(a, _)| a);
        self.close_bookmark_menu();
        let Some(act) = act else {
            return Vec::new();
        };
        match self.lib.bookmark_act(id, &act) {
            Ok(Some(url)) if act == BookmarkAct::OpenNewTab => {
                let Some(url) = from_records(&url) else {
                    return Vec::new();
                };
                let tab = self.new_tab(&url, Place::End, true);
                self.win.focus_when_ready = Some(tab);
                vec![UiAct::FocusPage]
            }
            Ok(_) => {
                if act == BookmarkAct::Remove {
                    self.forget_unkept_icons();
                }
                Vec::new()
            }
            Err(e) => {
                log::info!("the bookmark menu: {e}");
                Vec::new()
            }
        }
    }

    // ---- downloads ----

    /// The engine asks about a download (`file` is the name it proposes): it is saved under a clean, unique
    /// name in the downloads folder, or refused when there is none. The tab says whether it is a private one: a closed
    /// popup's page may start one while a window of the other kind is selected.
    pub(super) fn begin_download(&mut self, id: u64, tab: &str, file: &str, url: &str) {
        let now = (self.clock)();
        let private = is_private(tab);
        let win = self.window_of(tab).or_else(|| self.window_for(private));
        // The folder was made at the start, on a worker; it is made here only when it is gone (a download in the
        // first moment, or the folder was deleted), and a folder that cannot be made refuses the download. The free
        // name is looked up here, on the window's thread: at most `COPIES_MAX` + 2 checks, as few as the copies of
        // the name the folder holds.
        // sync-ok: one folder check and a bounded name check, once per download
        let ready = self.downloads.folder().is_some_and(|f| {
            f.is_dir()
                || std::fs::create_dir_all(f)
                    .inspect_err(|e| log::warn!("the downloads folder could not be made: {e}"))
                    .is_ok()
        });
        // The last private window is gone: nothing could show or end it.
        let path = if ready && (win.is_some() || !private) {
            (self.downloads).begin(id, (url, file), private, now, Path::exists)
        } else {
            None
        };
        if path.is_none() {
            log::info!("a download was refused (no folder, or no free name)");
        } else {
            let win = win.unwrap_or(self.front);
            self.download_wins.insert(id, (win, private));
            self.toast_in(win);
        }
        self.web.answer_download(id, path);
    }

    /// The window `win`'s downloads toast is asked for.
    fn toast_in(&mut self, win: WinId) {
        if win == self.win_id {
            self.win.toasts += 1;
        } else if let Some(w) = self.parked.get_mut(&win) {
            w.toasts += 1;
        }
    }

    /// Download `id` moved on. One that ended well is the toast of the window it started in, or when that one is gone of
    /// the window of its kind used last.
    pub(super) fn download_moved(&mut self, id: u64, ended: bool, finished: bool) {
        if !ended {
            return;
        }
        let from = self.download_wins.remove(&id);
        if finished {
            let (win, private) = from.map_or((None, false), |(w, p)| (Some(w), p));
            let win = (win.filter(|w| self.state_of(*w).is_some()))
                .or_else(|| self.window_for(private))
                .unwrap_or(self.front);
            self.toast_in(win);
        }
        self.recheck_close_ask();
    }

    /// How often this window's downloads toast was asked for.
    pub fn toasts(&self) -> u64 {
        self.win.toasts
    }

    /// Ctrl+J and the downloads button: the downloads tab opens, or comes to the front (Max, 2026-12-12).
    pub fn toggle_downloads(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Downloads)
    }

    /// The list's close: its tab closes.
    pub fn close_downloads(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Downloads)
    }

    /// Pause, resume or cancel on the list's row `id`.
    pub fn download_control(&mut self, id: i64, control: DownloadControl) {
        if let Some(engine) = self.downloads.control(id, control) {
            self.web.download_control(engine, control);
        }
    }

    /// Open on the list's row `id`: a finished download's file opens with its app. The disk is not looked at here
    /// (a network share or a removed drive could hold the UI): the launch worker does, and a file moved or deleted
    /// since comes back as [`Shell::download_gone`] (audit 2026-12-07, finding 19; review of PR 31, 6).
    pub fn download_open(&mut self, id: i64) -> Vec<UiAct> {
        self.downloads
            .open_target(id)
            .map(|p| vec![UiAct::OpenFile(id, p)])
            .unwrap_or_default()
    }

    /// Show in folder on the list's row `id`, checked by the worker as for Open.
    pub fn download_show(&mut self, id: i64) -> Vec<UiAct> {
        self.downloads
            .folder_target(id)
            .map(|p| vec![UiAct::ShowInFolder(id, p)])
            .unwrap_or_default()
    }

    /// The launch worker found no file for the row `id`: the row says so and offers only Remove.
    pub fn download_gone(&mut self, id: i64) {
        self.downloads.mark_gone(id);
    }

    /// Remove from the list on the row `id` (the file stays).
    pub fn download_remove(&mut self, id: i64) {
        self.downloads.remove(id);
    }

    // ---- find in page ----

    /// Ctrl+F: the bar opens (or its field takes the keys again, its text selected). A text it holds is
    /// searched again.
    pub fn open_find(&mut self) -> Vec<UiAct> {
        // A page tab's Slint page has no find (its settings page has its own search field).
        if self.internal_page().is_some() {
            return Vec::new();
        }
        self.close_menu();
        self.close_bookmark_menu();
        if !self.win.find.open {
            self.win.find.open = true;
            if !self.win.find.query.is_empty()
                && let Some(id) = self.active().map(str::to_string)
            {
                self.win.find.matches = None;
                self.start_find(&id);
            }
        }
        vec![UiAct::FocusFind]
    }

    /// The find field's text changed: it is searched for (an empty one ends the search).
    pub fn find_typed(&mut self, text: &str) {
        if !self.win.find.open || self.win.find.query == text {
            return;
        }
        self.win.find.query = text.to_string();
        self.win.find.matches = None;
        self.win.find.error = None;
        let Some(id) = self
            .active()
            .map(str::to_string)
            .filter(|id| self.has_view(id))
        else {
            return;
        };
        if text.is_empty() {
            self.web.find(&id, FindAsk::Stop);
        } else {
            self.start_find(&id);
        }
    }

    /// Searches the tab's page for the bar's text, as a new find with a number of its own. A tab whose page is not
    /// made yet is searched once its page has loaded (`WebEvent::Nav`'s arm), not now.
    pub(super) fn start_find(&mut self, id: &str) {
        self.find_seq += 1;
        if !self.has_view(id) || !self.pages.get(id).is_some_and(|p| p.ready) {
            return;
        }
        let ask = FindAsk::Start {
            text: self.win.find.query.clone(),
            seq: self.find_seq,
        };
        self.web.find(id, ask);
    }

    /// Enter, Shift+Enter, the arrows, F3: the next match (`forward`) or the one before.
    pub fn find_step(&mut self, forward: bool) {
        if !self.win.find.open || self.win.find.query.is_empty() {
            return;
        }
        if let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            let ask = if forward {
                FindAsk::Next
            } else {
                FindAsk::Previous
            };
            self.web.find(&id, ask);
        }
    }

    /// Escape or the close button: the marks go and the page takes the keys. The text is kept for the next
    /// Ctrl+F.
    pub fn close_find(&mut self) -> Vec<UiAct> {
        if !self.win.find.open {
            return Vec::new();
        }
        self.win.find.open = false;
        self.win.find.matches = None;
        self.win.find.error = None;
        if !self.win.find.query.is_empty()
            && let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            self.web.find(&id, FindAsk::Stop);
        }
        vec![UiAct::FocusPage]
    }

    pub fn find_bar(&self) -> &FindBar {
        &self.win.find
    }
}
