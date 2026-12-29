//! The link popup (Glance, as Zen has it): a link's page in a card over the dimmed page it came from. Alt+click,
//! the page menu's "Open link in popup" and a pinned tab's link to another site open it (`fb_web::glance`); Close,
//! a click outside and Escape end it, "Open as tab" and "Open in split" keep it.
//!
//! The popup is a page view like a tab's, with an id of its own, but it is in no tab list: it is not saved, listed
//! or counted. Kept as a tab it takes that same view, so the page does not load again. The page under it is stilled
//! and hidden by the airspace, as under an overlay, and the window draws the still dimmed with the card on it.

use fb_tabs::split::{Node, Side, Spot};

use super::nav::icon_site_matches;
use super::*;

/// Room for the button column beside the card (logical px): the buttons, their gap to the card and to the edge.
const COLUMN: f64 = 48.0;
/// The smallest card (logical px). In a smaller page area the link opens as a tab.
const MIN_W: f64 = 240.0;
const MIN_H: f64 = 160.0;
/// The card's corner radius (logical px; `ui/glance.slint` draws the same).
const RADIUS: f64 = 10.0;

/// One window's popup.
#[derive(Debug)]
pub(crate) struct Glance {
    /// The id its view has, and the tab it becomes.
    pub(super) tab: String,
    /// The tab it lies over.
    pub(super) owner: String,
    /// The card, in window client pixels, as the view was last placed.
    card: PhysRect,
    /// The view is shown.
    visible: bool,
    /// The card has grown: the view may show over it.
    arrived: bool,
    /// The view took the keys once.
    focused: bool,
    /// The close animation runs: the view is hidden and the card fades.
    leaving: bool,
    /// The page put an element in full screen: the card covers the page area.
    pub(super) full: bool,
}

/// What the window draws of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlanceShown {
    /// The card, in device pixels from the page area's corner.
    pub card: PhysRect,
    /// "Open in split" can act.
    pub can_split: bool,
    /// The close animation runs.
    pub leaving: bool,
}

/// Where the card goes in the page area `area` at `scale` device pixels per logical pixel: centred, with room for
/// the buttons at its right (and the same room at its left). None: the area is too small for one.
pub fn glance_card(area: PhysRect, scale: f32) -> Option<PhysRect> {
    let s = f64::from(if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    });
    let px = |v: f64| v.round() as i32;
    let side = px(f64::from(area.w) * 0.07).clamp(px(COLUMN * s), px(140.0 * s));
    let top = px(f64::from(area.h) * 0.04).clamp(px(6.0 * s), px(28.0 * s));
    let card = PhysRect {
        x: area.x + side,
        y: area.y + top,
        w: area.w - 2 * side,
        h: area.h - 2 * top,
    };
    (card.w >= px(MIN_W * s) && card.h >= px(MIN_H * s)).then_some(card)
}

impl Shell {
    /// The selected window's popup: its tab and the tab it lies over.
    pub fn glance(&self) -> Option<(&str, &str)> {
        self.win
            .glance
            .as_ref()
            .map(|g| (g.tab.as_str(), g.owner.as_str()))
    }

    /// The popup's card (window client pixels) and whether its view is shown, for the e2e.
    pub fn glance_view(&self) -> Option<(PhysRect, bool)> {
        self.win.glance.as_ref().map(|g| (g.card, g.visible))
    }

    /// The tab whose page the person is looking at: the popup's, else the front tab. The address field, the
    /// navigation buttons, the permission question and the keys speak for it.
    pub fn shown_tab(&self) -> Option<&str> {
        match &self.win.glance {
            Some(g) => Some(g.tab.as_str()),
            None => self.active(),
        }
    }

    /// [`Shell::shown_tab`]'s page.
    pub fn shown_page(&self) -> &PageState {
        match self
            .win
            .glance
            .as_ref()
            .and_then(|g| self.pages.get(&g.tab))
        {
            Some(p) => p,
            None => self.page(),
        }
    }

    /// What the window draws of the popup: nothing until the page under it is covered by its still (the window
    /// draws nothing under a view that shows).
    pub fn glance_shown(&self) -> Option<GlanceShown> {
        let g = self.win.glance.as_ref()?;
        if !self.page_covered() {
            return None;
        }
        Some(GlanceShown {
            card: PhysRect {
                x: g.card.x - self.win.bounds.x,
                y: g.card.y - self.win.bounds.y,
                ..g.card
            },
            can_split: self.glance_can_split(),
            leaving: g.leaving,
        })
    }

    /// No pane's view is on the screen: the window's own drawing shows.
    fn page_covered(&self) -> bool {
        self.win.air.phase == Phase::Still || self.web_panes().is_empty()
    }

    /// A page asked for `url` in the popup ([`WebEvent::Glance`]).
    pub(super) fn on_glance(&mut self, tab: &str, url: &str, asked: bool) -> Vec<UiAct> {
        if !fb_web::glance::is_web(url) {
            return Vec::new();
        }
        // Links inside the popup stay in it.
        if self.glance().is_some_and(|(g, _)| g == tab) {
            self.go_to(tab, url);
            return Vec::new();
        }
        // An agent's click: no popup over the page the person looks at.
        if self.window_of(tab).is_some() {
            let a = self.agent_asked(tab, false);
            if a.behind {
                let new = self.new_tab_behind(url, tab.to_string());
                if let Some(who) = a.who {
                    self.agent_opened.push((who, tab.to_string(), new));
                }
                return Vec::new();
            }
        }
        // Only a page on show is clicked.
        if !self.is_visible(tab) || self.app_page_of(tab).is_some() {
            return Vec::new();
        }
        // A pinned tab's rule. A tab that is not pinned, or a link on its own site, gets a new tab, as for any request
        // for a window: a frame of the page can make this one, and it must not move the page around it.
        if !asked {
            let pinned = (self.win.tabs.get(tab)).is_some_and(|t| t.pinned && !t.tile);
            let same = self
                .pages
                .get(tab)
                .is_some_and(|p| icon_site_matches(url, &p.url));
            if !pinned || same {
                let id = self.new_tab_by_page(url, tab.to_string());
                self.win.focus_when_ready = Some(id);
                return vec![UiAct::FocusPage];
            }
        }
        self.open_glance(tab, url)
    }

    /// Opens `url` in a popup over the tab `owner`. In a page area too small for a card it opens as a tab.
    pub(super) fn open_glance(&mut self, owner: &str, url: &str) -> Vec<UiAct> {
        self.drop_pick();
        self.focus_pane(owner);
        if self.active() != Some(owner) {
            return Vec::new();
        }
        let Some(card) = glance_card(self.win.bounds, self.win.ui_scale) else {
            let id = self.new_tab_by_page(url, owner.to_string());
            self.win.focus_when_ready = Some(id);
            return vec![UiAct::FocusPage];
        };
        self.drop_glance();
        // One thing over the page at a time.
        self.menu_opens();
        self.end_hold("glance");
        // The popup lies over the page: a page in full screen gives the window back first.
        self.end_full();
        let id = self.win.tabs.reserve_id();
        self.pages.insert(
            id.clone(),
            PageState {
                url: url.to_string(),
                loading: true,
                ..PageState::default()
            },
        );
        self.placed.insert(id.clone(), card);
        // Hidden until the page under it has given its still and gone.
        self.web.open(&id, url, card, false);
        self.web
            .set_view_corners(&Slot::page(&id), RADIUS * f64::from(self.win.ui_scale));
        self.win.glance = Some(Glance {
            tab: id,
            owner: owner.to_string(),
            card,
            visible: false,
            arrived: false,
            focused: false,
            leaving: false,
            full: false,
        });
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusPage]
    }

    /// Keeps the popup's view in step: placed at the card, shown once the page under it is covered and nothing
    /// else lies over the page area.
    pub(super) fn glance_step(&mut self) {
        // In full screen Escape is the page's: it leaves full screen first.
        let takes_escape = self
            .state_of(self.front)
            .and_then(|w| w.glance.as_ref())
            .is_some_and(|g| !g.full);
        self.glance_keys.set(takes_escape);
        let Some(g) = self.win.glance.as_ref() else {
            return;
        };
        let area = self.win.bounds;
        let card = if g.full {
            area
        } else {
            // A window made too small for a card keeps the popup, over all but the buttons' column.
            glance_card(area, self.win.ui_scale).unwrap_or_else(|| {
                let col = (COLUMN * f64::from(self.win.ui_scale)).round() as i32;
                PhysRect {
                    w: (area.w - col).max(0),
                    ..area
                }
            })
        };
        let show = g.arrived && !g.leaving && self.page_covered() && !self.overlay_open();
        let (tab, moved, changed, first) =
            (g.tab.clone(), g.card != card, g.visible != show, !g.focused);
        if moved {
            self.placed.insert(tab.clone(), card);
            self.web.set_bounds(&tab, card);
        }
        if changed {
            self.set_shown(&tab, show);
            if show && first {
                self.web.focus(&tab);
            }
        }
        if let Some(g) = self.win.glance.as_mut() {
            g.card = card;
            g.visible = show;
            g.focused |= show;
        }
    }

    /// The tab `tab` goes by itself, not by the person, who may be typing elsewhere by then: the keys move only when they
    /// are free, at once and when the next page's view is there. The window stays, with a new tab in place of its last.
    pub(super) fn close_by_itself(&mut self, tab: &str) -> Vec<UiAct> {
        self.win.focus_when_ready.take_if(|t| t == tab);
        let asked = self.win.focus_when_ready.clone();
        self.pass_last_behind(tab);
        let acts = self.close_tab_here(tab);
        if self.win.focus_when_ready != asked {
            self.win.ready_if_free = std::mem::replace(&mut self.win.focus_when_ready, asked);
        }
        if_free(acts)
    }

    /// The popup's view and records go. Nothing else moves: [`Shell::close_glance`] brings the page back.
    pub(super) fn drop_glance(&mut self) -> bool {
        let Some(g) = self.win.glance.take() else {
            return false;
        };
        self.win.shown.remove(&g.tab);
        // A question still open is denied (its view may stay for a download).
        self.perms.tab_moved(&g.tab, None);
        self.perms.tab_closed(&g.tab);
        self.flush_perms();
        // Asked before the sleep records go, which forget its downloads.
        let downloads: Vec<u64> = (self.download_tabs.iter())
            .filter(|(_, t)| **t == g.tab)
            .map(|(id, _)| *id)
            .collect();
        self.pages.remove(&g.tab);
        self.placed.remove(&g.tab);
        self.audio.remove(&g.tab);
        self.forget_sleep(&g.tab);
        self.win.site_menu = None;
        // A download it started goes on with its view hidden: closing the view could end it.
        if !downloads.is_empty() {
            self.web.set_visible(&g.tab, false);
            self.web.set_muted(&g.tab, true);
            for id in downloads {
                self.glance_lingering
                    .insert(id, (self.win_id, g.tab.clone()));
            }
        } else {
            self.web.close(&g.tab);
        }
        self.glance_keys.set(false);
        true
    }

    /// The first page of the tab `tab` turned out to be a file, the download `id`: the tab has nothing to show, and its
    /// address must not be opened again (a wake, a restart, Ctrl+Shift+T), or the file is downloaded twice. A tab a page
    /// opened for the link goes, as in Chrome; any other stays, a blank one.
    pub(super) fn empty_tab_downloads(&mut self, tab: &str, id: u64) -> Vec<UiAct> {
        if let Some(p) = self.pages.get_mut(tab) {
            p.url = START_PAGE.to_string();
            p.asked_url.clear();
            p.title.clear();
        }
        if !self.page_opened.contains(tab) || self.win.tabs.get_any(tab).is_none() {
            return Vec::new();
        }
        // Not for a refused download: no end of it is told.
        if self.download_wins.contains_key(&id) {
            self.glance_lingering
                .insert(id, (self.win_id, tab.to_string()));
        }
        self.close_by_itself(tab)
    }

    /// The tab `tab` goes by itself. Was it the last one its page opened behind it, the one before it is that now, so
    /// the next one still goes after the ones opened so before.
    fn pass_last_behind(&mut self, tab: &str) {
        let page = self.last_behind.iter().find(|(_, last)| *last == tab);
        let Some(page) = page.map(|(page, _)| page.clone()) else {
            return;
        };
        let left = (self.win.tabs.index_of(tab))
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.win.tabs.tabs().get(i))
            .map(|t| t.id.clone())
            .filter(|l| *l != page && self.page_opened.contains(l));
        match left {
            Some(left) => self.last_behind.insert(page, left),
            None => self.last_behind.remove(&page),
        };
    }

    /// The views ended popups and empty tabs left in the window `win` for their downloads go with it, as its tabs'
    /// views do.
    pub(super) fn close_glance_lingering(&mut self, win: WinId) {
        let gone: BTreeSet<String> = (self.glance_lingering.values())
            .filter(|(w, _)| *w == win)
            .map(|(_, tab)| tab.clone())
            .collect();
        self.glance_lingering.retain(|_, (w, _)| *w != win);
        for tab in gone {
            self.web.close(&tab);
        }
    }

    /// The popup goes by itself: the page under it takes the keys only when they are free.
    pub(super) fn glance_ends(&mut self) -> Vec<UiAct> {
        if_free(self.close_glance())
    }

    /// Ends the popup: back to the page under it, which takes the keys.
    pub fn close_glance(&mut self) -> Vec<UiAct> {
        if !self.drop_glance() {
            return Vec::new();
        }
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusPage]
    }

    /// The card's way in ran out ([`Shell::glance_shown`] said it is drawn): its view shows.
    pub fn glance_arrived(&mut self) {
        if let Some(g) = self.win.glance.as_mut() {
            g.arrived = true;
        }
        self.glance_step();
    }

    /// The close animation begins (the window ends it with [`Shell::close_glance`]).
    pub fn leave_glance(&mut self) {
        if let Some(g) = self.win.glance.as_mut() {
            g.leaving = true;
        }
        self.glance_step();
    }

    /// The popup's page asked for full screen, or left it.
    pub(super) fn glance_full(&mut self, on: bool) {
        if let Some(g) = self.win.glance.as_mut() {
            g.full = on;
            let radius = if on {
                0.0
            } else {
                RADIUS * f64::from(self.win.ui_scale)
            };
            self.web.set_view_corners(&Slot::page(&g.tab), radius);
        }
        self.glance_step();
    }

    /// "Open in split" can act: the tab under the popup takes a pane beside it (never a pinned tab, as for any
    /// split), and both panes fit.
    pub fn glance_can_split(&self) -> bool {
        let Some(g) = &self.win.glance else {
            return false;
        };
        let plain = self.win.tabs.get(&g.owner).is_some_and(|t| !t.pinned)
            && self.app_page_of(&g.owner).is_none();
        let alone = Node::Pane(g.owner.clone());
        let tree = self.win.tabs.split_of(&g.owner).unwrap_or(&alone);
        plain
            && tree
                .joined(
                    &g.owner,
                    &g.tab,
                    Spot::Beside(Side::Right),
                    self.split_area(),
                    self.split_limits(),
                )
                .is_ok()
    }

    /// The popup becomes a tab after the one under it, in front, or (`split`) a pane beside it. Its view goes on as
    /// it is: nothing loads again.
    pub fn keep_glance(&mut self, split: bool) -> Vec<UiAct> {
        if split && !self.glance_can_split() {
            return Vec::new();
        }
        self.end_full();
        // Gone as a popup before the front changes, which would otherwise end it.
        let Some(g) = self.win.glance.take() else {
            return Vec::new();
        };
        self.glance_keys.set(false);
        let id = self
            .win
            .tabs
            .open_as(g.tab, &Place::After(g.owner.clone()), true);
        if split {
            let (area, limits) = (self.split_area(), self.split_limits());
            if let Err(why) =
                self.win
                    .tabs
                    .split_add(&g.owner, &id, Spot::Beside(Side::Right), area, limits)
            {
                log::info!("no split: {why:?}");
            }
            self.end_full();
        }
        self.web
            .set_view_corners(&Slot::page(&id), self.win.page_corners);
        self.front_changed(Some(&g.owner));
        // It was on the screen already: no switch effect.
        self.win.switch = None;
        // The tab under it may still be hidden (behind the new tab, or a pane of the new split).
        self.sync_panes();
        vec![self.keys_to_front()]
    }

    /// Every pinned tab's page has the link rule's script, and no other tab's (a tile goes anywhere).
    pub(super) fn sync_link_glance(&mut self) {
        let want: BTreeSet<String> = std::iter::once(&self.win)
            .chain(self.parked.values())
            .flat_map(|w| w.tabs.all_tabs())
            .filter(|t| t.pinned && !t.tile && self.has_view(&t.id))
            .map(|t| t.id.clone())
            .collect();
        if want == self.linked {
            return;
        }
        for id in self.linked.difference(&want) {
            self.web.set_link_glance(id, false);
        }
        for id in want.difference(&self.linked) {
            self.web.set_link_glance(id, true);
        }
        self.linked = want;
    }
}
