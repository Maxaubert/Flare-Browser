//! Tiles (docs/tiles.md): tabs with a home address at the top of the sidebar. The model keeps which tabs are tiles
//! ([`fb_tabs::tabs::PageTab::tile`]); their homes are here, by tab id, for every window.

use fb_tabs::restore::URL_MAX;
use fb_tabs::tabs::PageTab;
use fb_web::url::host_label;

use super::nav::{NEW_TAB, icon_site_matches};
use super::*;

/// Where a tile goes back to, and what its box shows wherever the tab is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    pub url: String,
    pub title: String,
    pub icon: Option<Vec<u8>>,
    /// The address the icon was seen on: the home's own site.
    pub icon_url: String,
    pub tint: Option<SavedTint>,
    /// The icon the person picked in place of the site's (`icon_pack::Face`).
    pub face: Option<String>,
}

impl Home {
    /// A home nobody has been at yet.
    fn at(url: String) -> Self {
        Self {
            title: host_label(&url).to_string(),
            url,
            ..Self::default()
        }
    }
}

/// An address a tile can have as its home: a web page, short enough to be saved.
fn home_url(url: &str) -> Option<String> {
    let url = savable(url).filter(|u| recordable(u))?;
    (url.chars().count() <= URL_MAX).then_some(url)
}

/// The same page, whatever its site makes of the address (`https`, `www.`, a slash at the end, a `#part`).
fn same_page(a: &str, b: &str) -> bool {
    let bare = |u: &str| {
        let u = without_fragment(u);
        let u = u.split_once("://").map_or(u, |(_, rest)| rest);
        let u = u.strip_prefix("www.").unwrap_or(u);
        u.trim_end_matches('/').to_string()
    };
    bare(a) == bare(b)
}

impl Shell {
    pub fn tile_home(&self, id: &str) -> Option<&Home> {
        self.tiles.get(id)
    }

    /// The address "Add to tiles" and "Use this page as home" take: the page the tab `id` is at. None: it has none that
    /// can be a home, or it is a private tab.
    pub(super) fn home_here(&self, id: &str) -> Option<String> {
        if is_private(id) || self.app_page_of(id).is_some() {
            return None;
        }
        let page = self.pages.get(id).filter(|p| !p.untouched)?;
        home_url(&self.saved_url(id, page))
    }

    /// The tab menu's "Add to tiles" can act on the tab `id`.
    pub fn can_tile(&self, id: &str) -> bool {
        !self.win.tabs.is_tile(id) && self.home_here(id).is_some()
    }

    /// A tile is on another page than its home ("Go to home", "Use this page as home").
    pub(super) fn tile_away(&self, id: &str) -> bool {
        let Some(home) = self.tiles.get(id) else {
            return false;
        };
        let page = self.pages.get(id);
        page.is_some_and(|p| !same_page(&self.saved_url(id, p), &home.url))
    }

    /// Makes the tab `id` a tile; the page it is at is its home.
    pub fn add_tile(&mut self, id: &str) -> bool {
        let Some(url) = self.home_here(id) else {
            return false;
        };
        if !self.win.tabs.make_tile(id, false) {
            return false;
        }
        self.tiles.insert(id.to_string(), Home::at(url));
        self.note_home(id);
        // As for a pinned tab: kept awake when the setting says so, out of its split, with no link rule.
        if self.sleeper.config().pinned_awake && self.woke_from_level_1(id) {
            self.web.resume(id);
        }
        self.sync_panes();
        self.sync_link_glance();
        true
    }

    /// The tile `id` is a normal tab again. One that nobody opened has no page to keep: it closes.
    pub fn remove_tile(&mut self, id: &str) -> Vec<UiAct> {
        let Some(cold) = (self.win.tabs.get(id)).and_then(|t| t.tile.then_some(t.cold)) else {
            return Vec::new();
        };
        self.win.tabs.set_pinned(id, false);
        self.tiles.remove(id);
        self.sync_link_glance();
        self.forget_unkept_icons();
        if cold {
            self.close_tab_here(id)
        } else {
            Vec::new()
        }
    }

    /// The tile `id` was dragged to the place `at` among the tiles.
    pub fn place_tile(&mut self, id: &str, at: usize) {
        let tabs = &self.win.tabs;
        let Some(from) = (tabs.index_of(id)).filter(|&f| f != at && tabs.is_tile(id)) else {
            return;
        };
        // A slot is a gap between tabs, counted with the tab still in its place.
        let slot = if from < at { at + 1 } else { at };
        self.win
            .tabs
            .reorder(id, slot.min(self.win.tabs.tile_count()));
    }

    /// The tile `id` was let go over the list, at the place `at` of all tabs: a normal tab there. One that nobody opened
    /// comes along asleep.
    pub fn tile_to_list(&mut self, id: &str, at: usize) {
        if !self.win.tabs.is_tile(id) {
            return;
        }
        self.win.tabs.set_pinned(id, false);
        self.tiles.remove(id);
        let from = self.win.tabs.index_of(id).unwrap_or(0);
        self.win
            .tabs
            .reorder(id, if from < at { at + 1 } else { at });
        self.sync_link_glance();
        self.forget_unkept_icons();
    }

    /// What the page says of the tile's home: its title while the tab is there, and the icon of its site.
    pub(super) fn note_home(&mut self, id: &str) {
        let (Some(home), Some(p)) = (self.tiles.get_mut(id), self.pages.get(id)) else {
            return;
        };
        if p.failed.is_none() && !p.title.is_empty() && same_page(&p.committed, &home.url) {
            home.title = saved_title(p);
        }
        if p.favicon.is_some() && icon_site_matches(&p.favicon_url, &home.url) {
            home.icon.clone_from(&p.favicon);
            home.icon_url.clone_from(&p.favicon_url);
            home.tint = p.tint;
        }
    }

    /// The tile `id` gets the home `url`. A tab that sleeps or stands at the old home goes there now; one that is on another
    /// page stays, and goes there after its next close or start. False: `url` cannot be one.
    pub fn set_home(&mut self, id: &str, url: &str) -> bool {
        let (Some(url), Some(old)) = (home_url(url), self.tiles.get(id).cloned()) else {
            return false;
        };
        let moves = !same_page(&old.url, &url) && !self.tile_away(id);
        let mut home = Home::at(url.clone());
        home.face = old.face;
        if icon_site_matches(&old.icon_url, &url) {
            home.icon = old.icon;
            home.icon_url = old.icon_url;
            home.tint = old.tint;
        }
        self.tiles.insert(id.to_string(), home);
        if moves && self.has_view(id) {
            self.go_to(id, &url);
        } else if moves {
            self.sleep_at_home(id);
        }
        self.note_home(id);
        true
    }

    /// "Go to home": the tile comes to the front, at its home.
    pub fn go_home(&mut self, id: &str) -> Vec<UiAct> {
        let Some(url) = self.tiles.get(id).map(|h| h.url.clone()) else {
            return Vec::new();
        };
        if self.has_view(id) {
            self.go_to(id, &url);
        } else {
            self.sleep_at_home(id);
        }
        let acts = self.pick(id);
        if acts.is_empty() {
            vec![UiAct::FocusPage]
        } else {
            acts
        }
    }

    /// The page state of the tile `id`, which has no view: asleep at its home.
    pub(super) fn sleep_at_home(&mut self, id: &str) {
        let Some(home) = self.tiles.get(id) else {
            return;
        };
        let before = self.pages.get(id).map_or(0, |p| p.favicon_gen);
        let page = PageState {
            url: home.url.clone(),
            title: home.title.clone(),
            // Its first load comes back to a page the person has: not a visit.
            visited: home.url.clone(),
            favicon_gen: before + 1,
            favicon: home.icon.clone(),
            favicon_url: home.icon_url.clone(),
            tint: home.tint,
            ..PageState::default()
        };
        self.restore.remove(id);
        self.pages.insert(id.to_string(), page);
        self.asleep.insert(id.to_string());
    }

    /// A tile as it is saved: at its home, wherever the tab is now.
    pub(super) fn saved_tile(&self, id: &str) -> Option<SavedTab> {
        let home = self.tiles.get(id)?;
        let icon = home.icon.clone().filter(|b| b.len() <= ICON_MAX);
        Some(SavedTab {
            url: home.url.clone(),
            title: home.title.clone(),
            pinned: true,
            tile: true,
            awake: self.keep_awake.contains(id),
            icon_url: if icon.is_some() {
                home.icon_url.clone()
            } else {
                String::new()
            },
            icon,
            tint: home.tint,
            face: home.face.clone(),
            ..SavedTab::default()
        })
    }

    /// The saved tile `t` came back as the tab `id`.
    pub(super) fn adopt_tile(&mut self, id: &str, t: &SavedTab) {
        let icon = (t.icon.clone()).filter(|_| saved_icon_ok(&t.icon_url, &t.url));
        let mut home = Home::at(t.url.clone());
        if !t.title.is_empty() && t.title != NEW_TAB {
            home.title.clone_from(&t.title);
        }
        home.tint = t.tint.filter(|_| icon.is_some() || t.icon.is_none());
        if icon.is_some() {
            home.icon = icon;
            home.icon_url.clone_from(&t.icon_url);
        }
        home.face = (t.face.as_deref())
            .and_then(crate::icon_pack::Face::read)
            .map(|f| f.text());
        self.win.tabs.make_tile(id, true);
        self.tiles.insert(id.to_string(), home);
        self.sleep_at_home(id);
    }

    // ---- the icon the person picks ----

    /// "Change icon...": the card opens over the page (`icon_picker.rs`).
    pub fn edit_icon(&mut self, id: &str) -> Vec<UiAct> {
        if !self.win.tabs.is_tile(id) {
            return Vec::new();
        }
        self.lib.end_suggest();
        self.menu_opens();
        self.win.icon_edit = Some(id.to_string());
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusIcons]
    }

    /// The tile whose icon the open card changes.
    pub fn icon_edited(&self) -> Option<&str> {
        let id = self.win.icon_edit.as_deref()?;
        self.win.tabs.is_tile(id).then_some(id)
    }

    pub fn close_icon_edit(&mut self) -> Vec<UiAct> {
        if self.win.icon_edit.take().is_none() {
            return Vec::new();
        }
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusPage]
    }

    /// The tile `id` shows the icon `face` (None: its site's).
    pub fn set_face(&mut self, id: &str, face: Option<String>) {
        if let Some(home) = self.tiles.get_mut(id) {
            home.face = face;
        }
    }

    // ---- the home address typed in the centered bar ----

    /// "Change address...": the centered bar opens with the tile's home in it.
    pub fn edit_home(&mut self, id: &str) -> Vec<UiAct> {
        if !self.tiles.contains_key(id) {
            return Vec::new();
        }
        let acts = self.open_omni();
        if self.win.omni == Omni::Open {
            self.win.home_edit = Some(id.to_string());
        }
        acts
    }

    /// The home the centered bar changes, while it does.
    pub fn home_edited(&self) -> Option<&str> {
        let id = (self.win.home_edit.as_ref()).filter(|_| self.win.omni != Omni::Closed)?;
        self.tiles.get(id).map(|h| h.url.as_str())
    }

    /// Enter or a click in the centered bar while it changes a home: `picked` is the row, else `text` was typed. None: it
    /// does not change one. A text that is no address keeps the bar open.
    pub(super) fn home_typed(
        &mut self,
        picked: Option<Picked>,
        text: &str,
        fade: bool,
    ) -> Option<Vec<UiAct>> {
        let id = self.win.home_edit.clone()?;
        let url = match picked {
            Some(Picked::Url(u)) => Some(u),
            Some(Picked::Tab(t)) => self.home_here(&t),
            None => fb_web::url::normalize_url(text).ok(),
        };
        if !url.is_some_and(|u| self.set_home(&id, &u)) {
            return Some(Vec::new());
        }
        Some(self.close_omni(fade))
    }

    // ---- a window that closes ----

    /// The selected window closes and another one takes its tiles: their tabs go to sleep where they are, and leave it.
    pub(super) fn park_tiles(&mut self) -> Vec<PageTab> {
        let tiles = self.win.tabs.take_tiles();
        for t in &tiles {
            self.park_tab(&t.id);
        }
        tiles
    }

    /// The selected window takes in the tiles of one that closed. A home it has already is not taken twice.
    pub(super) fn take_in_tiles(&mut self, mut tiles: Vec<PageTab>) {
        let here = |s: &Self, url: &str| {
            let mut mine = s.win.tabs.tabs().iter().filter(|t| t.tile);
            mine.any(|t| (s.tiles.get(&t.id)).is_some_and(|h| same_page(&h.url, url)))
        };
        tiles.retain(|t| {
            let twice = (self.tiles.get(&t.id)).is_none_or(|h| here(self, &h.url));
            if twice {
                self.release_tab(&t.id, None, false);
            }
            !twice
        });
        self.win.tabs.adopt_tiles(tiles);
        self.sync_link_glance();
    }
}
