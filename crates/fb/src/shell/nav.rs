//! Addresses, the session and the closed tabs, and the pages that open as tabs.

use fb_tabs::restore::{SavedRoom, SavedWindow, has_hidden_tabs};
use fb_tabs::tabs::PageTab;

use super::*;

/// The address without its `#fragment`: two that differ only there are the same page.
pub(super) fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

/// An address the history and the bookmarks keep: an `http` or `https` page.
pub fn recordable(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// An address read from `browser.db` that the engine may open: an `http` or `https` page. The app writes no
/// other, but the file may have been changed or damaged: a `javascript:` or `file:` address from it is never
/// opened. (Not the address field's stricter rule: a visited address may be longer than the field takes.)
pub fn from_records(url: &str) -> Option<String> {
    if recordable(url) {
        Some(url.to_string())
    } else {
        log::warn!("an address from the records was not opened: it is not a web page");
        None
    }
}

/// A saved address the engine may open (the address field's rule: `http`, `https`, `about:blank`, a file of this PC), in
/// its parsed form. Anything else (an extension page, a file on a server) is not restored.
pub fn restorable(url: &str) -> Option<String> {
    // A saved address is a full one: text with no scheme is not guessed at.
    if !(url.eq_ignore_ascii_case(START_PAGE) || url.contains("://")) {
        return None;
    }
    fb_web::url::local_file(url).or_else(|| normalize_url(url).ok())
}

/// The address a tab is saved with, so the restore opens it again: the address itself when it may be
/// restored, else its origin (an address over the length cap, from a link or a redirect), else none.
pub fn savable(url: &str) -> Option<String> {
    if let Some(u) = restorable(url) {
        return Some(u);
    }
    let rest = url.find("://").map(|at| at + 3)?;
    let end = url[rest..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |n| rest + n);
    restorable(&format!("{}/", &url[..end]))
}

/// The title a tab is saved with: none for a page that failed (its title is then the error, not the
/// page's).
/// Does an icon read at `icon_url` belong to the site a tab is saved at? Same host name, else it is dropped.
pub(super) fn icon_site_matches(icon_url: &str, tab_url: &str) -> bool {
    let site = |u: &str| {
        let h = fb_web::url::host_label(u).to_ascii_lowercase();
        h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
    };
    !icon_url.is_empty() && site(icon_url) == site(tab_url)
}

/// May a saved icon be taken back for a tab at `tab_url`? Its address is http(s), and on the tab's own site.
pub(super) fn saved_icon_ok(icon_url: &str, tab_url: &str) -> bool {
    (icon_url.starts_with("https://") || icon_url.starts_with("http://"))
        && icon_site_matches(icon_url, tab_url)
}

/// The saved tabs that can come back, each with its place in the file. The browser's own pages come back as their tabs
/// too (`fb:settings`).
pub(super) fn usable_tabs(saved: &[SavedTab]) -> Vec<(usize, SavedTab)> {
    (saved.iter().enumerate())
        .filter_map(|(i, t)| {
            let url = match AppPage::from_saved(&t.url) {
                Some(p) => p.saved_url().to_string(),
                None => restorable(&t.url)?,
            };
            Some((i, SavedTab { url, ..t.clone() }))
        })
        .collect()
}

pub(super) fn saved_title(p: &PageState) -> String {
    if p.failed.is_some() {
        String::new()
    } else {
        clean_title(&p.title)
    }
}

pub(super) const NEW_TAB: &str = "New tab";

/// A row's title: what a local page waits for, "New tab" for a new one, else the page's title, else its address.
pub fn tab_title(p: &PageState) -> String {
    if let Some(title) = p.wait.as_ref().and_then(|w| w.title()) {
        title
    } else if p.new_tab && p.failed.is_none() {
        NEW_TAB.to_string()
    } else if !p.title.trim().is_empty() {
        p.title.clone()
    } else if !shown_address(&p.url).is_empty() {
        p.url.clone()
    } else {
        NEW_TAB.to_string()
    }
}

impl Shell {
    // ---- the address bar and navigation ----

    /// The address field's Enter: an address, a file of this PC or a search, in the tab in front. Text that
    /// may not open (`javascript:`, a file on a server) is refused and changes nothing. True when the page goes somewhere.
    pub fn submit_address(&mut self, text: &str) -> bool {
        let picked = self.lib.selected().and_then(|i| self.lib.pick(i));
        self.end_suggest();
        let picked = match picked {
            Some(Picked::Tab(id)) => return !self.pick(&id).is_empty(),
            Some(Picked::Url(u)) => Some(u),
            None => None,
        };
        // Enter on the internal page's own name, untouched (the field shows it while the page is up), keeps the page.
        // Typed text is a search even when it is the name ("history" on the History page).
        if picked.is_none()
            && !self.win.typed_over_page
            && self
                .internal_page()
                .is_some_and(|p| text.trim() == p.label())
        {
            return true;
        }
        // A picked suggestion is an address from the records, as a click on it takes it (`from_records`): never the
        // typed text's rule, whose length cap refused a visited address over 2048 characters (audit 2026-12-06, 39).
        let url = match picked {
            Some(u) => match from_records(&u) {
                Some(u) => u,
                None => return false,
            },
            None => match typed_address(text) {
                Ok(u) => u,
                Err(e) => {
                    log::info!("the address was refused: {e:?}");
                    return false;
                }
            },
        };
        let Some(id) = self.active().map(str::to_string) else {
            return false;
        };
        self.go_to(&id, &url);
        true
    }

    /// Sends the tab `id` to `url`. While the probe tab waits for the extension, the new address replaces
    /// the held one, so the engine's answer does not overwrite it.
    pub(super) fn go_to(&mut self, id: &str, url: &str) {
        // The tab under the popup is sent somewhere (the address field, a bookmark): the popup ends.
        if self.glance().is_some_and(|(_, owner)| owner == id) {
            self.close_glance();
        }
        // A page tab that goes somewhere (its address field, a bookmark, a history row) becomes a web tab in its
        // place: the browser's page has no view to send.
        if self.app_page_of(id).is_some() {
            self.page_tab_goes(id, url);
            return;
        }
        // Sent somewhere: the tab is like any other, and where it lands is a visit, the new tab's own address too.
        if let Some(p) = self.pages.get_mut(id) {
            // A server's answer on its way does not take the tab back.
            p.wait = None;
            p.asked_url.clear();
            p.own.send(url);
            if p.start_load {
                p.untouched = false;
                p.start_load = false;
                p.end_new_tab();
                p.visited.clear();
            }
        }
        if self.hold_tab.as_deref() == Some(id)
            && let Some(held) = &mut self.held_url
        {
            *held = url.to_string();
            return;
        }
        if let Some(p) = self.pages.get_mut(id) {
            p.url = url.to_string();
            // The person goes there: a visit, also at a site just forgotten.
            if p.quiet.take().is_some() {
                p.visited.clear();
            }
        }
        // Its page stopped working: the old view takes no address, so it gets a new one there.
        if self.page_is_gone(id) {
            return self.remake_view(id);
        }
        self.web.navigate(id, url);
    }

    /// The page of the tab `id` stopped working (its process ended), so its view is of no use.
    fn page_is_gone(&self, id: &str) -> bool {
        (self.pages.get(id)).is_some_and(|p| p.failed.is_some() && !p.ready)
            && !self.asleep.contains(id)
    }

    /// The tab `id` gets a new view at its address.
    fn remake_view(&mut self, id: &str) {
        let Some((url, led)) =
            (self.pages.get(id)).map(|p| (p.address().to_string(), p.own.is_led()))
        else {
            return;
        };
        let front = self.active() == Some(id);
        self.perms.tab_closed(id);
        self.web.close(id);
        // The new view starts awake and silent: the old one's sleep and sound go with it.
        self.audio.remove(id);
        self.woke_from_level_1(id);
        self.win.shown.remove(id);
        if self.win.full.as_deref() == Some(id) {
            self.win.full = None;
        }
        self.make_view(id, &url, front);
        if led && let Some(p) = self.pages.get_mut(id) {
            p.own = led_if(true);
        }
        // A pane beside the focused one is shown again at its box.
        self.sync_panes();
    }

    /// The page tab `id` becomes a web tab at `url`: a new tab takes its place (pinned as it was, in front when it
    /// was), and the page tab goes. It is not kept for Ctrl+Shift+T (it was the browser's page, not a site).
    fn page_tab_goes(&mut self, id: &str, url: &str) {
        // In a split the new tab takes over the page tab's pane.
        if self.win.tabs.split_of(id).is_some() {
            return self.pane_tab_goes(id, url);
        }
        let front = self.active() == Some(id);
        let pinned = self.win.tabs.get(id).is_some_and(|t| t.pinned);
        let at = self.win.tabs.index_of(id);
        let new = self.new_tab(url, Place::After(id.to_string()), front);
        self.win.app_tabs.forget(id);
        self.win.tabs.close(id);
        if pinned {
            // Pinning puts it at the end of the pinned group: it goes back to the page tab's place among them.
            self.win.tabs.set_pinned(&new, true);
            if let Some(at) = at {
                self.win.tabs.reorder(&new, at);
            }
        }
        if self.win.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        if front {
            self.win.focus_when_ready = Some(new);
        }
    }

    /// [`Shell::page_tab_goes`] for a page tab that is a pane: the new tab takes its box.
    fn pane_tab_goes(&mut self, id: &str, url: &str) {
        let front = self.active() == Some(id);
        if self.win.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        let new = self.win.tabs.open(&Place::After(id.to_string()), false);
        self.win.tabs.split_hand_over(id, &new);
        self.win.app_tabs.forget(id);
        self.win.tabs.close(id);
        self.make_view(&new, url, front);
        if front {
            self.win.focus_when_ready = Some(new);
            self.front_changed(None);
        } else {
            self.sync_panes();
        }
    }

    /// A second launch's address: a new tab at the end, in front, its page taking the keys once it exists.
    pub fn open_handed(&mut self, url: &str) -> Vec<UiAct> {
        self.close_menu();
        let id = self.new_tab(url, Place::End, true);
        self.win.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    // ---- the session ----

    /// The address a tab is saved with: the one its page is at (not one still loading), else the one asked
    /// for; the probe tab's held address while it waits.
    pub(super) fn saved_url(&self, id: &str, p: &PageState) -> String {
        if self.hold_tab.as_deref() == Some(id)
            && let Some(held) = &self.held_url
        {
            return held.clone();
        }
        if p.committed.is_empty() {
            p.address().to_string()
        } else {
            p.committed.clone()
        }
    }

    /// What is saved now: every normal window's tabs, tab in front, sidebar and place, the window used last first, and
    /// the closed tabs.
    pub fn session(&self) -> Session {
        let mut ids = self.windows();
        let first = self.normal_window();
        ids.retain(|id| !self.private_window(*id));
        ids.sort_by_key(|id| Some(*id) != first);
        let mut windows = ids
            .into_iter()
            .filter_map(|id| self.state_of(id))
            .map(|w| self.saved_window(w))
            .filter(|w| !w.tabs.is_empty() || has_hidden_tabs(&w.rooms))
            // Windows of the last run that are not back: their tabs are not lost by this save.
            .chain(self.unopened.iter().map(|(_, w)| w.clone()));
        let first = windows.next().unwrap_or_default();
        Session {
            tabs: first.tabs,
            active: first.active,
            sidebar: first.sidebar,
            splits: first.splits,
            place: first.place,
            rooms: first.rooms,
            others: windows.collect(),
            closed: self.closed.clone(),
        }
    }

    /// One window as it is saved.
    pub(super) fn saved_window(&self, w: &WinState) -> SavedWindow {
        let front = (w.tabs.active(), w.tabs.splits());
        let (tabs, active, splits) = self.saved_set(w, w.tabs.tabs(), front);
        let rooms = (w.tabs.rooms().iter().enumerate())
            .map(|(k, r)| {
                let mut room = SavedRoom {
                    label: r.label.clone(),
                    front: r.is_front(),
                    ..SavedRoom::default()
                };
                if !room.front {
                    (room.tabs, room.active, room.splits) =
                        self.saved_set(w, w.tabs.room_tabs(k), w.tabs.room_view(k));
                }
                room
            })
            .collect();
        SavedWindow {
            tabs,
            active,
            sidebar: w.sidebar,
            splits,
            place: w.place,
            rooms,
        }
    }

    /// The tabs `list` of the window `w` as they are saved, with the place of the one in front, and their splits.
    fn saved_set(
        &self,
        w: &WinState,
        list: &[PageTab],
        (front, trees): (Option<&str>, &[Node<String>]),
    ) -> (Vec<SavedTab>, usize, Vec<Node<usize>>) {
        // Where each tab stands in the saved list, for the splits.
        let mut saved: BTreeMap<&str, usize> = BTreeMap::new();
        let tabs = list
            .iter()
            .filter(|t| !is_private(&t.id))
            .filter(|t| w.app_tabs.kind_of(&t.id).is_some() || self.pages.contains_key(&t.id))
            .inspect(|t| {
                saved.insert(t.id.as_str(), saved.len());
            })
            .filter_map(|t| {
                if let Some(page) = w.app_tabs.kind_of(&t.id) {
                    return Some(SavedTab {
                        url: page.saved_url().to_string(),
                        title: page.title().to_string(),
                        pinned: t.pinned,
                        ..SavedTab::default()
                    });
                }
                if t.tile
                    && let Some(tile) = self.saved_tile(&t.id)
                {
                    return Some(tile);
                }
                let p = self.pages.get(&t.id)?;
                // An address over the reader's cap is saved as its origin when that can open, so the tab
                // comes back. Any other address is saved as it is (the restore parses and checks it), so
                // this runs on every change without a parse per tab.
                let url = self.saved_url(&t.id, p);
                let url = if url.chars().count() > URL_MAX {
                    savable(&url).unwrap_or(url)
                } else {
                    url
                };
                // Kept with the tab so a sleeping one comes back with its icon and colour, but only when the
                // icon was read on the site the tab is saved at (a late icon of the site it came from stays out).
                let icon_ok = p.favicon.is_some() && icon_site_matches(&p.favicon_url, &url);
                Some(SavedTab {
                    awake: self.keep_awake.contains(&t.id),
                    by_page: p.own.is_led(),
                    face: None,
                    icon: p
                        .favicon
                        .as_ref()
                        .filter(|b| icon_ok && b.len() <= ICON_MAX)
                        .cloned(),
                    icon_url: if icon_ok {
                        p.favicon_url.clone()
                    } else {
                        String::new()
                    },
                    tint: if p.favicon.is_some() && !icon_ok {
                        None
                    } else {
                        p.tint
                    },
                    url,
                    title: saved_title(p),
                    pinned: t.pinned,
                    tile: false,
                })
            })
            .collect();
        let splits = trees
            .iter()
            .filter_map(|s| s.filter_map(&mut |id: &String| saved.get(id.as_str()).copied()))
            .collect();
        let active = (front.and_then(|a| list.iter().position(|t| t.id == a))).unwrap_or(0);
        (tabs, active, splits)
    }

    /// The closed tabs, oldest first.
    pub fn closed(&self) -> &[ClosedTab] {
        &self.closed
    }

    /// A tab closed here can open again.
    pub fn can_reopen(&self) -> bool {
        !self.win.private && !self.closed.is_empty()
    }

    /// Ctrl+Shift+T: the tab closed last opens again where it stood, in front, with its pinned flag. Its old
    /// title shows until the page says its own.
    pub fn reopen_closed(&mut self) -> Vec<UiAct> {
        // They are normal tabs.
        if self.win.private {
            return Vec::new();
        }
        let Some(c) = self.closed.pop() else {
            return Vec::new();
        };
        self.close_menu();
        let id = self.new_tab(&c.tab.url, Place::End, true);
        if c.tab.pinned {
            self.win.tabs.set_pinned(&id, true);
        }
        if c.tab.awake {
            self.keep_awake.insert(id.clone());
        }
        self.win.tabs.reorder(&id, c.index);
        if let Some(p) = self.pages.get_mut(&id) {
            p.title = c.tab.title;
            if c.tab.by_page {
                p.own = led_if(true);
            }
        }
        self.win.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    /// Back, forward, reload and stop of the tab in front. A page tab (Settings, History, Bookmarks, Downloads) has none of
    /// them: its page is the browser's own. The answer says who takes the keys.
    pub fn go(&mut self, nav: Nav) -> Vec<UiAct> {
        if let Some(id) = self.shown_tab().map(str::to_string) {
            self.go_in(&id, nav);
        }
        Vec::new()
    }

    pub(super) fn go_in(&mut self, id: &str, nav: Nav) {
        if self.app_page_of(id).is_some() {
            return;
        }
        match nav {
            Nav::Reload => self.reload(id),
            _ => {
                self.touch(id);
                if let Some(p) = self.pages.get_mut(id) {
                    p.quiet = None;
                    let goes = match nav {
                        Nav::Back => p.can_back,
                        Nav::Forward => p.can_forward,
                        _ => true,
                    };
                    if goes {
                        p.wait = None;
                    }
                }
                self.web.go(id, nav);
            }
        }
    }

    /// The internal page open over the page area, if any.
    pub fn internal_page(&self) -> Option<InternalPage> {
        // In a split several pages may be up: the focused pane's counts, and a web pane has none.
        if self.front_in_split() {
            let section = self.section_of(self.app_page_of(self.active()?)?);
            return self.page_up(section).then_some(section);
        }
        [
            InternalPage::History,
            InternalPage::Bookmarks,
            InternalPage::Downloads,
            InternalPage::Shield,
            InternalPage::Extensions,
            InternalPage::Settings,
            InternalPage::Setup,
        ]
        .into_iter()
        .find(|p| self.page_up(*p))
    }

    /// Every internal page flag goes down (the front tab changed, or another page shows in its tab). The answer is
    /// the one that was up.
    pub(super) fn close_pages_quiet(&mut self) -> Option<InternalPage> {
        let was = self.internal_page();
        self.win.typed_over_page = false;
        for page in std::mem::take(&mut self.win.pages_up) {
            self.shut_page(page);
        }
        self.win.settings_open = false;
        self.win.setup_open = false;
        self.win.bookmarks_open = false;
        was
    }

    /// The internal page `page` shows in the page area (its tab is in front): its flag goes up, the others down.
    pub(super) fn show_page(&mut self, page: InternalPage) {
        if self.internal_page() == Some(page) {
            return;
        }
        if AppPage::of(page) == AppPage::Settings {
            self.last_section = page;
        }
        // A split keeps its other panes' pages up.
        if self.front_in_split() {
            self.win.typed_over_page = false;
            self.sync_page_flags();
            return;
        }
        self.close_pages_quiet();
        self.raise_page(page);
    }

    /// Raises the flag of the internal page `page`.
    pub(super) fn raise_page(&mut self, page: InternalPage) {
        if matches!(
            page,
            InternalPage::History
                | InternalPage::Downloads
                | InternalPage::Shield
                | InternalPage::Extensions
        ) && !self.page_up(page)
        {
            self.win.pages_up.push(page);
        }
        match page {
            InternalPage::History => self.lib.open_history(),
            InternalPage::Bookmarks => self.win.bookmarks_open = true,
            InternalPage::Downloads => {
                self.downloads.set_open(true);
                self.downloads.note_seen(self.downloads_here());
            }
            InternalPage::Shield => {
                self.shield.set_open(true);
                self.clear.confirm = false;
            }
            InternalPage::Extensions => self.exts.set_open(true),
            InternalPage::Settings => self.win.settings_open = true,
            InternalPage::Setup => self.win.setup_open = true,
        }
    }

    /// Some internal page's flag is up: the window may be drawing it.
    pub(super) fn any_page_up(&self) -> bool {
        [
            InternalPage::History,
            InternalPage::Bookmarks,
            InternalPage::Downloads,
            InternalPage::Shield,
            InternalPage::Extensions,
            InternalPage::Settings,
            InternalPage::Setup,
        ]
        .into_iter()
        .any(|p| self.page_up(p))
    }

    /// The internal page `page`'s flag is up.
    pub(super) fn page_up(&self, page: InternalPage) -> bool {
        match page {
            InternalPage::History
            | InternalPage::Downloads
            | InternalPage::Shield
            | InternalPage::Extensions => self.win.pages_up.contains(&page),
            InternalPage::Bookmarks => self.win.bookmarks_open,
            InternalPage::Settings => self.win.settings_open,
            InternalPage::Setup => self.win.setup_open,
        }
    }

    /// Lowers the flag of the internal page `page`.
    pub(super) fn lower_page(&mut self, page: InternalPage) {
        match page {
            InternalPage::Bookmarks => self.win.bookmarks_open = false,
            InternalPage::Settings => self.win.settings_open = false,
            InternalPage::Setup => self.win.setup_open = false,
            _ => {
                self.win.pages_up.retain(|p| *p != page);
                self.shut_page(page);
            }
        }
    }

    /// The app-wide object behind `page` closes, unless another window has the page up.
    pub(super) fn shut_page(&mut self, page: InternalPage) {
        if self.parked.values().any(|w| w.pages_up.contains(&page)) {
            return;
        }
        match page {
            InternalPage::History => self.lib.close_history(),
            InternalPage::Downloads => self.downloads.set_open(false),
            InternalPage::Shield => self.shield.set_open(false),
            InternalPage::Extensions => self.exts.set_open(false),
            InternalPage::Bookmarks | InternalPage::Settings | InternalPage::Setup => {}
        }
    }

    /// The browser's own page the tab `id` shows (a page tab); None for a web tab.
    pub fn app_page_of(&self, id: &str) -> Option<AppPage> {
        self.win.app_tabs.kind_of(id)
    }

    /// The tab of the browser's page `page`, when it is open.
    pub fn app_tab(&self, page: AppPage) -> Option<&str> {
        self.win.app_tabs.id_of(page)
    }

    /// The internal page a page tab shows when it comes to the front: the settings tab its section shown last.
    pub(super) fn section_of(&self, page: AppPage) -> InternalPage {
        match page {
            AppPage::History => InternalPage::History,
            AppPage::Bookmarks => InternalPage::Bookmarks,
            AppPage::Downloads => InternalPage::Downloads,
            AppPage::Settings => self.last_section,
            AppPage::Setup => InternalPage::Setup,
        }
    }

    /// Opens the internal page `page` in its tab (Max, 2026-12-12): the tab is made after the tab in front, or
    /// switched to when it is open (one tab per page). The settings tab shows the section asked for. Its button, its
    /// key and the settings page's list all come here.
    pub(super) fn open_page(&mut self, page: InternalPage) -> Vec<UiAct> {
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        if AppPage::of(page) == AppPage::Settings {
            self.last_section = page;
            if !self.win.private && !self.settings_tab_open() {
                self.reset_clear();
            }
        }
        let before = self.active().map(str::to_string);
        // Its tab is in another room: it comes here.
        let brought = (self.app_tab(AppPage::of(page)).map(str::to_string))
            .is_some_and(|id| self.win.tabs.bring_here(&id));
        let opened = self
            .win
            .app_tabs
            .open_or_switch(&mut self.win.tabs, AppPage::of(page));
        if opened.front_changed || brought {
            self.front_changed(before.as_deref());
        } else {
            self.show_page(page);
        }
        vec![page.focus()]
    }

    /// The page's own close (its X, Escape on it): its tab closes, and the front goes back to the tab it was opened
    /// from.
    pub(super) fn close_page(&mut self, page: AppPage) -> Vec<UiAct> {
        match self.app_tab(page).map(str::to_string) {
            Some(id) => self.close_tab(&id),
            None => Vec::new(),
        }
    }

    /// The tab whose site the ad blocking is about: the tab in front, or under a page tab the web tab used last.
    pub(super) fn site_tab(&self) -> Option<String> {
        let active = self.active()?;
        if self.app_page_of(active).is_none() {
            return Some(active.to_string());
        }
        self.win
            .tabs
            .mru()
            .iter()
            .find(|id| self.app_page_of(id).is_none() && self.win.tabs.index_of(id).is_some())
            .cloned()
    }

    /// The page of [`Shell::site_tab`] (an empty one when there is none).
    pub(super) fn site_page(&self) -> &PageState {
        if self.win.glance.is_some() {
            return self.shown_page();
        }
        match self.site_tab().and_then(|id| self.pages.get(&id)) {
            Some(p) => p,
            None => self.page(),
        }
    }

    /// Reloads the tab `id`. A tab whose page stopped working gets a new view at the same address.
    pub(super) fn reload(&mut self, id: &str) {
        // A sleeping tab (the menu's Reload on a tab behind) loads its saved address, still behind.
        if self.wake(id, false) {
            return;
        }
        if self.page_is_gone(id) {
            self.remake_view(id);
        } else if let Some(p) = self.pages.get_mut(id) {
            let url = p.committed.clone();
            p.own.reload(&url);
            self.web.go(id, Nav::Reload);
        }
    }

    /// A section picked in the settings page's list (PR 28): it shows in the settings tab. The one shown already:
    /// the keys go to it.
    pub fn open_section(&mut self, page: InternalPage) -> Vec<UiAct> {
        self.open_page(page)
    }

    /// Ctrl+, (PR 24) and the title bar's cog (PR 28): the settings tab opens at the section shown last (the
    /// extensions and ad blocking sections included), or comes to the front when it is open (Max, 2026-12-12).
    pub fn toggle_settings(&mut self) -> Vec<UiAct> {
        let page = match self.app_tab(AppPage::Settings) {
            Some(id) if self.active() == Some(id) => {
                self.internal_page().unwrap_or(self.last_section)
            }
            _ => self.last_section,
        };
        self.open_page(page)
    }

    /// The first-run setup opens in its tab (the first start, and Settings > Look's "Run setup again").
    pub fn open_setup(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Setup)
    }

    /// The setup's end (Start browsing, Skip, Escape): its tab closes and the front goes back to the tab before.
    pub fn close_setup(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Setup)
    }

    /// The settings page's close: its tab closes.
    pub fn close_settings(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Settings)
    }
}
