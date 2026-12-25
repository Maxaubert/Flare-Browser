//! Split view in the window (docs/spec.md section 7): which tabs' views are shown and where, the focused pane,
//! the tab menu's split rows and video full screen. The layout tree is `fb_tabs::split`, the splits and their rows
//! are the tab model's.
//!
//! "Front tab" means "focused pane" everywhere: [`Shell::active`]. What may be asked of the others is whether
//! they are visible ([`Shell::is_visible`]).

use fb_tabs::split::{Axis as SplitAxis, Gap, Limits, Node, Rect, Side, Spot};

use super::*;

/// The room around the panes of a split, for the focused pane's ring (logical px).
pub const RING_INSET: i32 = 3;

/// Tells a page to leave full screen. Its answer means nothing.
const EXIT_FULL: &str =
    "void (document.fullscreenElement && document.exitFullscreen().catch(() => {}))";

/// The split as the window draws it. Boxes are device pixels from the page area's corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitShown {
    /// Each pane: its tab, its box, and the browser's own page it draws (none for a web page).
    pub panes: Vec<(String, PhysRect, Option<InternalPage>)>,
    /// The gaps between the panes, and whether each stands between panes side by side.
    pub gaps: Vec<(PhysRect, bool)>,
    /// The focused pane's box (the ring goes around it).
    pub focused: PhysRect,
    /// The focused pane is a blank one: the built-in new tab page is drawn in its box.
    pub blank_focused: bool,
}

impl Shell {
    // ---- what is visible ----

    pub(super) fn split_limits(&self) -> Limits {
        Limits::at(f64::from(self.win.ui_scale))
    }

    /// Where the panes of a split go: the page area less the ring's room.
    pub(super) fn split_area(&self) -> Rect {
        let inset = (f64::from(RING_INSET) * f64::from(self.win.ui_scale)).round() as i32;
        Rect {
            x: self.win.bounds.x + inset,
            y: self.win.bounds.y + inset,
            w: (self.win.bounds.w - 2 * inset).max(0),
            h: (self.win.bounds.h - 2 * inset).max(0),
        }
    }

    /// The boxes of the split in front. None when the front tab is shown alone: it is in no split, its video is in
    /// full screen, or the window is too small for every pane (the split is kept and comes back when it fits).
    fn split_boxes(&self) -> Option<Vec<(String, PhysRect)>> {
        let active = self.win.tabs.active()?;
        if self.win.full.as_deref() == Some(active) {
            return None;
        }
        let tree = self.win.tabs.split_of(active)?;
        let limits = self.split_limits();
        let boxes = tree.panes(self.split_area(), limits.gap);
        let sized = self.win.bounds.w > 0 && self.win.bounds.h > 0;
        if sized
            && boxes
                .iter()
                .any(|(_, r)| r.w < limits.min_w || r.h < limits.min_h)
        {
            return None;
        }
        Some(
            boxes
                .into_iter()
                .map(|(id, r)| {
                    let at = PhysRect {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    };
                    (id, at)
                })
                .collect(),
        )
    }

    /// More than one pane shows.
    pub(super) fn front_in_split(&self) -> bool {
        self.split_boxes().is_some()
    }

    /// The panes shown now and their boxes: one (the front tab over the whole page area) with no split.
    pub fn panes(&self) -> Vec<(String, PhysRect)> {
        self.split_boxes().unwrap_or_else(|| {
            self.win
                .tabs
                .active()
                .map(|a| (a.to_string(), self.win.bounds))
                .into_iter()
                .collect()
        })
    }

    /// The box of the tab `id`, when it is shown.
    pub fn pane_of(&self, id: &str) -> Option<PhysRect> {
        self.panes()
            .into_iter()
            .find(|(p, _)| p == id)
            .map(|(_, r)| r)
    }

    /// The tab `id` is shown: in front, or a pane beside it.
    pub fn is_visible(&self, id: &str) -> bool {
        self.pane_of(id).is_some()
    }

    /// The focused pane's box (the whole page area with no split).
    pub fn focused_box(&self) -> PhysRect {
        self.active()
            .and_then(|a| self.pane_of(a))
            .unwrap_or(self.win.bounds)
    }

    /// The visible panes that are web pages with a view: what an overlay stills and hides.
    pub(super) fn web_panes(&self) -> Vec<String> {
        self.panes()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                self.app_page_of(id).is_none()
                    && self.has_view(id)
                    && !self.newtab_covers(id)
                    && !self.blank_pane(id)
            })
            .collect()
    }

    /// The gaps of the split shown, in window client pixels; none without one.
    pub(super) fn split_gaps(&self) -> Vec<Gap> {
        match self.active().and_then(|a| self.win.tabs.split_of(a)) {
            Some(tree) if self.front_in_split() => {
                tree.gaps(self.split_area(), self.split_limits().gap)
            }
            _ => Vec::new(),
        }
    }

    /// The split as the window draws it.
    pub fn split_shown(&self) -> Option<SplitShown> {
        let boxes = self.split_boxes()?;
        let active = self.win.tabs.active()?;
        let local = |r: PhysRect| PhysRect {
            x: r.x - self.win.bounds.x,
            y: r.y - self.win.bounds.y,
            ..r
        };
        let focused = boxes.iter().find(|(id, _)| id == active).map(|(_, r)| *r)?;
        Some(SplitShown {
            panes: boxes
                .into_iter()
                .map(|(id, r)| {
                    let page = self.app_page_of(&id).map(|p| self.section_of(p));
                    (id, local(r), page)
                })
                .collect(),
            gaps: self
                .split_gaps()
                .into_iter()
                .map(|g| {
                    let r = PhysRect {
                        x: g.rect.x,
                        y: g.rect.y,
                        w: g.rect.w,
                        h: g.rect.h,
                    };
                    (local(r), g.axis == SplitAxis::Row)
                })
                .collect(),
            focused: local(focused),
            blank_focused: self.newtab_covers(active),
        })
    }

    // ---- keeping the views in step ----

    /// Brings the views in step with the panes: a view no longer shown hides, each pane's view is placed, woken and
    /// shown, and the browser's own pages of the panes are up. With one pane and no split just left, this only
    /// hides what was left shown.
    pub(super) fn sync_panes(&mut self) {
        let panes = self.panes();
        let split = panes.len() > 1;
        let was = std::mem::replace(&mut self.win.split_up, split);
        let stale: Vec<String> = self
            .win
            .shown
            .iter()
            // The old views a new tab waits over stay up (`hold.rs`).
            .filter(|id| self.win.hold.is_none() && !panes.iter().any(|(p, _)| p == *id))
            .cloned()
            .collect();
        for id in stale {
            if self.has_view(&id) {
                self.set_shown(&id, false);
                self.web.set_background(&id, true);
            } else {
                self.win.shown.remove(&id);
            }
        }
        if !split && !was {
            return;
        }
        // The panes' pages are up, the others down (also once the split is gone).
        self.sync_page_flags();
        // Views stay shown while their stills are on the way, and hidden once the stills are drawn.
        let may_show = self.win.air.phase != Phase::Still && self.win.reveal.is_none();
        for (id, area) in panes {
            if self.app_page_of(&id).is_some() {
                continue;
            }
            if self.asleep.contains(&id) {
                // While the start's extensions settle only the front view is made.
                if self.hold_tab.is_none() {
                    self.wake(&id, may_show);
                }
                continue;
            }
            if !self.pages.contains_key(&id) {
                continue;
            }
            if self.placed.get(&id) != Some(&area) && !self.is_held(&id) {
                self.placed.insert(id.clone(), area);
                self.web.set_bounds(&id, area);
            }
            if self.woke_from_level_1(&id) {
                self.web.resume(&id);
            }
            if may_show
                && !self.win.shown.contains(&id)
                && !self.newtab_covers(&id)
                && !self.blank_pane(&id)
            {
                self.web.set_background(&id, false);
                self.set_shown(&id, true);
            }
        }
    }

    /// The browser's own pages of the panes are up, the others down.
    pub(super) fn sync_page_flags(&mut self) {
        let want: Vec<InternalPage> = self
            .panes()
            .iter()
            .filter_map(|(id, _)| self.app_page_of(id))
            .map(|k| self.section_of(k))
            .collect();
        for page in [
            InternalPage::History,
            InternalPage::Bookmarks,
            InternalPage::Downloads,
            InternalPage::Shield,
            InternalPage::Extensions,
            InternalPage::Settings,
            InternalPage::Setup,
        ] {
            match (want.contains(&page), self.page_up(page)) {
                (true, false) => self.raise_page(page),
                (false, true) => self.lower_page(page),
                _ => {}
            }
        }
    }

    /// Another visible pane becomes the focused one: its page took the keys, or a click landed in its box. Nothing
    /// hides or shows; what follows the front tab (the address bar, find, the extension popup) follows it.
    pub(super) fn focus_pane(&mut self, id: &str) {
        if self.active() == Some(id) || !self.is_visible(id) {
            return;
        }
        let before = self.active().map(str::to_string);
        if !self.win.tabs.pick(id) {
            return;
        }
        self.drop_glance();
        self.win.switch = None;
        self.lib.end_suggest();
        self.win.omni = Omni::Closed;
        self.win.quick = Omni::Closed;
        self.win.pick = None;
        self.win.bookmark_menu = None;
        self.win.tool_menu = None;
        self.win.site_menu = None;
        self.win.typed_over_page = false;
        self.close_ext_popup("another pane took the keys");
        if let Some(b) = before.as_deref()
            && self.has_view(b)
        {
            self.ask_thumb(b);
            if self.win.find.open && !self.win.find.query.is_empty() {
                self.web.find(b, FindAsk::Stop);
            }
        }
        self.win.find.matches = None;
        self.win.find.error = None;
        if self.win.find.open && !self.win.find.query.is_empty() && self.has_view(id) {
            self.start_find(id);
        }
        self.sync_panes();
        self.follow_overlay(Instant::now());
    }

    /// A left click at `(x, y)` (window client pixels). A pane with no view of its own on show (a browser page, a
    /// blank page) takes the focus by it; a web pane says so itself when its view takes the keys.
    pub fn split_click(&mut self, x: i32, y: i32) -> Vec<UiAct> {
        // With no web pane nothing is stilled: a list, dialog or bubble over the page area takes its own click.
        if self.overlay_open() || self.win.glance.is_some() {
            return Vec::new();
        }
        let Some(boxes) = self.split_boxes() else {
            return Vec::new();
        };
        let hit = boxes
            .into_iter()
            .find(|(_, r)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
            .map(|(id, _)| id);
        match hit {
            Some(id) if self.active() != Some(id.as_str()) && !self.win.shown.contains(&id) => {
                self.focus_pane(&id);
                vec![self.keys_to_front()]
            }
            _ => Vec::new(),
        }
    }

    /// A page went into or out of full screen: it covers the whole window ([`Shell::page_full`]), and the other panes of
    /// a split hide until it ends.
    pub(super) fn full_screen(&mut self, id: &str, on: bool) {
        if on && self.is_visible(id) && self.app_page_of(id).is_none() {
            if self.front_in_split() {
                self.focus_pane(id);
            }
            self.win.full = Some(id.to_string());
        } else if !on && self.win.full.as_deref() == Some(id) {
            self.win.full = None;
        } else {
            return;
        }
        self.sync_panes();
    }

    /// The page in full screen in this window, if any: the front tab, or the link popup. The window then covers its
    /// monitor and shows only that page.
    pub fn page_full(&self) -> Option<&str> {
        if let Some(g) = self.win.glance.as_ref().filter(|g| g.full) {
            return Some(&g.tab);
        }
        self.win
            .full
            .as_deref()
            .filter(|id| self.active() == Some(id))
    }

    /// The app ends the full screen (another tab, a bar, Escape with the keys in the window): the window comes back at
    /// once, and the page is told, so its own buttons follow. True when there was one.
    pub fn end_full(&mut self) -> bool {
        let popup = self.win.glance.as_ref().filter(|g| g.full);
        let id = if let Some(id) = popup.map(|g| g.tab.clone()) {
            self.glance_full(false);
            id
        } else if let Some(id) = self.win.full.take() {
            self.sync_panes();
            id
        } else {
            return false;
        };
        if self.has_view(&id) {
            self.own_seq += 1;
            self.web.run_quiet_script(&id, self.own_seq, EXIT_FULL);
        }
        true
    }

    // ---- the tab menu ----

    /// "Split with current tab" can act on the tab `id`: it and the front tab are two unpinned tabs not yet side by
    /// side, and both panes fit. The setup page covers the window, so it is in no split.
    pub(super) fn can_split(&self, id: &str) -> bool {
        let Some(target) = self.active() else {
            return false;
        };
        let plain = |t: &str| {
            self.win.tabs.get(t).is_some_and(|t| !t.pinned)
                && self.app_page_of(t) != Some(AppPage::Setup)
        };
        if target == id || !plain(target) || !plain(id) {
            return false;
        }
        let (target, id) = (target.to_string(), id.to_string());
        let alone = Node::Pane(target.clone());
        let tree = self.win.tabs.split_of(&target).unwrap_or(&alone);
        !tree.contains(&id)
            && tree
                .joined(
                    &target,
                    &id,
                    Spot::Beside(Side::Right),
                    self.split_area(),
                    self.split_limits(),
                )
                .is_ok()
    }

    /// The menu's "Split with current tab": the tab `id` goes to the right of the focused pane.
    pub(super) fn split_with_current(&mut self, id: &str) -> Vec<UiAct> {
        if !self.can_split(id) {
            return Vec::new();
        }
        let Some(target) = self.active().map(str::to_string) else {
            return Vec::new();
        };
        let (area, limits) = (self.split_area(), self.split_limits());
        if let Err(why) =
            self.win
                .tabs
                .split_add(&target, id, Spot::Beside(Side::Right), area, limits)
        {
            log::info!("no split: {why:?}");
            return Vec::new();
        }
        self.end_full();
        self.win.switch = None;
        self.sync_panes();
        vec![self.keys_to_front()]
    }

    /// The menu's "Remove from split": the tab `id` leaves and moves to just after the group.
    pub(super) fn split_remove(&mut self, id: &str) -> Vec<UiAct> {
        if !self.win.tabs.split_remove(id) {
            return Vec::new();
        }
        self.sync_panes();
        vec![self.keys_to_front()]
    }

    /// The menu's "Separate all": the split of the tab `id` ends.
    pub(super) fn split_separate(&mut self, id: &str) -> Vec<UiAct> {
        if !self.win.tabs.split_dissolve(id) {
            return Vec::new();
        }
        self.sync_panes();
        vec![self.keys_to_front()]
    }

    /// The row at `index`'s place in a split's group (`RowView::group`), and whether that group is shown.
    pub(super) fn group_of(&self, index: usize) -> (i32, bool) {
        let tabs = self.win.tabs.tabs();
        let Some(tree) = tabs.get(index).and_then(|t| self.win.tabs.split_of(&t.id)) else {
            return (0, false);
        };
        let same = |i: usize| tabs.get(i).is_some_and(|t| tree.contains(&t.id));
        let before = index.checked_sub(1).is_some_and(same);
        let group = match (before, same(index + 1)) {
            (false, _) => 1,
            (true, true) => 2,
            (true, false) => 3,
        };
        (group, self.win.tabs.in_front_split(&tabs[index].id))
    }
}
