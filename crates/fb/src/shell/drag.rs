//! A tab dragged from the sidebar (split view, step 2): over the sidebar it reorders, over the page area it shows
//! where a split would be and makes it on release, anywhere else nothing happens. And a gap of a split dragged to
//! resize it. The zone rules are `fb_tabs::drag_zone`; the windows of the preview and the chip are `drag_glue`.

use fb_tabs::drag_zone::{Areas, Kind, Zone, zone};
use fb_tabs::split::{Axis as SplitAxis, Node, Rect, Side, Spot};
use fb_tabs::tab_drag::DRAG_SLOP;

use super::*;

/// Where the carried pointer is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Over {
    /// Also a carry that has no window to judge by (the helper's and the hook's row moves): a reorder.
    #[default]
    Sidebar,
    Page,
    /// The top row, the find bar or the docked terminal: a release changes nothing.
    Elsewhere,
    /// Outside the window: a release gives the tab a window of its own.
    Outside,
}

/// What a press on a row keeps for the drag, beside the carry itself.
pub(super) struct Carried {
    /// The tab in front before the press: a cancel goes back to it.
    earlier: Option<String>,
    /// The tab whose view (or split) shows while the pointer is over the page.
    base: String,
    /// The press's x, the sidebar's right end and the window's size, logical px. None: rows only.
    frame: Option<(f64, f64, (f64, f64))>,
    over: Over,
    zone: Option<Zone<String>>,
}

/// A gap held: which one, and where the pointer took it.
pub(super) struct GapDrag {
    /// The tab in front at the press: another one in front ends the drag.
    tab: String,
    path: Vec<usize>,
    index: usize,
    axis: SplitAxis,
    /// The pointer's distance from the gap's start along the axis, and that start at the press.
    grab: i32,
    from: i32,
}

/// A live carry as the window draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragShown {
    /// The carried tab and its title.
    pub id: String,
    pub title: String,
    pub over: Over,
    /// The box the carried tab would take (window client pixels) and what a release there does.
    pub preview: Option<(PhysRect, Kind)>,
}

fn opposite(side: Side) -> Side {
    match side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
    }
}

fn rect(r: PhysRect) -> Rect {
    Rect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

impl Shell {
    // ---- the drag of a tab ----

    /// A press on the row at `index`, the pointer at `y` along the sidebar; `top` is where the first row
    /// starts. The tab comes to the front at once; a move past the slop carries it.
    pub fn drag_press(&mut self, index: usize, y: f64, top: f64) -> Vec<UiAct> {
        let Some(tab) = self.win.tabs.tabs().get(index).cloned() else {
            return Vec::new();
        };
        let pinned = self.win.tabs.pinned_count();
        let (first, count) = if tab.pinned {
            (0, pinned)
        } else {
            (pinned, self.win.tabs.len() - pinned)
        };
        let lanes = row_lanes(self.win.tabs.len(), top);
        self.win
            .drag
            .press(&tab.id, index, y, lanes, row_span(first, count, top), false);
        self.win.drag_ids = self.tab_ids();
        let earlier = self.active().map(str::to_string);
        let acts = self.pick(&tab.id);
        // What the page shows while the pointer is over it: the tab in front before. A press on the front tab itself
        // shows its own split, else the tab used last before it.
        let base = match &earlier {
            Some(e) if *e != tab.id => e.clone(),
            _ if self.win.tabs.split_of(&tab.id).is_some() => tab.id.clone(),
            _ => self
                .win
                .tabs
                .mru()
                .iter()
                .find(|t| {
                    **t != tab.id
                        && self.win.tabs.get(t).is_some()
                        && self.app_page_of(t) != Some(AppPage::Setup)
                })
                .cloned()
                .unwrap_or_else(|| tab.id.clone()),
        };
        self.win.carried = Some(Carried {
            earlier,
            base,
            frame: None,
            over: Over::Sidebar,
            zone: None,
        });
        acts
    }

    /// The window the last press was in: the pointer's `x` then, the sidebar's right end and the window's size
    /// (logical px). Without it a drag only reorders.
    pub fn drag_frame(&mut self, x: f64, side_right: f64, window: (f64, f64)) {
        if let Some(c) = self.win.carried.as_mut() {
            c.frame = Some((x, side_right, window));
        }
    }

    /// The pointer moved along the sidebar.
    pub fn drag_move(&mut self, y: f64) {
        let x = self.win.carried.as_ref().and_then(|c| c.frame).map(|f| f.0);
        self.drag_to(x.unwrap_or(0.0), y);
    }

    /// The pointer of a held row is at `(x, y)` (logical px of the window). The acts are the keys' place after a
    /// change of the front tab; a move gives none.
    pub fn drag_to(&mut self, x: f64, y: f64) {
        if self.drag_stale() {
            self.drag_drop_carry();
            return;
        }
        if self.win.drag.carry().is_none() {
            return;
        }
        let frame = self.win.carried.as_ref().and_then(|c| c.frame);
        // A pull toward the page is a carry too, not only a move along the rows.
        if frame.is_some_and(|f| (x - f.0).abs() >= DRAG_SLOP) {
            self.win.drag.lift();
        }
        self.win.drag.moved(y);
        let Some(carry) = self.win.drag.carry().filter(|c| c.live) else {
            return;
        };
        let id = carry.id.clone();
        let Some((_, side_right, window)) = frame else {
            return;
        };
        let scale = f64::from(self.win.ui_scale);
        let at = ((x * scale).floor() as i32, (y * scale).floor() as i32);
        let page = self.win.bounds;
        let over = if x < 0.0 || y < 0.0 || x >= window.0 || y >= window.1 {
            Over::Outside
        } else if at.0 >= page.x
            && at.0 < page.x + page.w
            && at.1 >= page.y
            && at.1 < page.y + page.h
        {
            Over::Page
        } else if x < side_right {
            Over::Sidebar
        } else {
            Over::Elsewhere
        };
        let Some(c) = self.win.carried.as_mut() else {
            return;
        };
        c.over = over;
        let shown = c.zone.take();
        let base = c.base.clone();
        match over {
            Over::Sidebar => self.front_for_drag(&id),
            Over::Elsewhere | Over::Outside => {}
            Over::Page => {
                self.front_for_drag(&base);
                let next = self.zone_at(&id, &base, at, shown.as_ref());
                if let Some(c) = self.win.carried.as_mut() {
                    c.zone = next;
                }
            }
        }
    }

    /// Brings `id` to the front for the drag: no tab-switch motion, and the keys stay where they are.
    fn front_for_drag(&mut self, id: &str) {
        if self.active() != Some(id) && self.win.tabs.get(id).is_some() {
            let _ = self.pick(id);
            self.win.switch = None;
        }
    }

    fn zone_at(
        &self,
        dragged: &str,
        base: &str,
        at: (i32, i32),
        shown: Option<&Zone<String>>,
    ) -> Option<Zone<String>> {
        let setup = |t: &str| self.app_page_of(t) == Some(AppPage::Setup);
        // A pinned tab goes in as a copy, and a browser page has no second one.
        let pinned = self.win.tabs.get(dragged).is_some_and(|t| t.pinned);
        if setup(dragged) || setup(base) || (pinned && self.app_page_of(dragged).is_some()) {
            return None;
        }
        let pinned_base = self.win.tabs.get(base).is_some_and(|t| t.pinned);
        if pinned_base && self.app_page_of(base).is_some() {
            return None;
        }
        // A split the window is too small to show takes no pane.
        let tree = match self.win.tabs.split_of(base) {
            Some(_) if !self.front_in_split() => return None,
            Some(tree) => tree.clone(),
            None => Node::Pane(base.to_string()),
        };
        let areas = Areas {
            page: rect(self.win.bounds),
            split: self.split_area(),
            limits: self.split_limits(),
            scale: f64::from(self.win.ui_scale),
        };
        zone(&tree, &dragged.to_string(), at, &areas, shown)
    }

    /// The press ended: a carried tab lands at its slot, or in the zone shown; anywhere else nothing changes.
    pub fn drag_release(&mut self) -> Vec<UiAct> {
        if self.drag_stale() {
            self.drag_drop_carry();
            return Vec::new();
        }
        let live = self.dragging_any();
        let (over, zone) = self
            .win
            .carried
            .as_ref()
            .map(|c| (c.over, c.zone.clone()))
            .unwrap_or_default();
        if live && over == Over::Outside {
            let id = self.win.drag.carry().map(|c| c.id.clone());
            let mut acts = self.drag_cancel();
            acts.extend(id.map(|tab| UiAct::TearOff { tab, dragged: true }));
            return acts;
        }
        if live && (over == Over::Elsewhere || (over == Over::Page && zone.is_none())) {
            return self.drag_cancel();
        }
        self.win.carried = None;
        let Release::Drop { id, slot } = self.win.drag.release() else {
            return Vec::new();
        };
        match zone.filter(|_| over == Over::Page) {
            Some(zone) => self.drop_on_page(&id, zone),
            None => {
                self.win.tabs.reorder(&id, slot);
                // A row carried out of its split's rows left the split.
                self.sync_panes();
                Vec::new()
            }
        }
    }

    /// Escape, a right click or a lost grab (audit 2026-12-07, finding 20): nothing moves, the carry ends and the tab
    /// in front before the press comes back.
    pub fn drag_cancel(&mut self) -> Vec<UiAct> {
        let live = self.dragging_any();
        self.win.drag.cancel();
        let earlier = self.win.carried.take().and_then(|c| c.earlier);
        match earlier.filter(|_| live) {
            Some(e) => {
                self.front_for_drag(&e);
                vec![self.keys_to_front()]
            }
            None => Vec::new(),
        }
    }

    /// Ends the carry and nothing else.
    fn drag_drop_carry(&mut self) {
        self.win.drag.cancel();
        self.win.carried = None;
    }

    /// A pinned tab stays pinned in its block: the answer is a new tab at the same address. Any other tab is itself.
    fn unpinned(&mut self, id: &str) -> String {
        if !self.win.tabs.get(id).is_some_and(|t| t.pinned) {
            return id.to_string();
        }
        let url = self
            .pages
            .get(id)
            .map(|p| p.url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| START_PAGE.to_string());
        self.new_tab(&url, Place::End, false)
    }

    fn drop_on_page(&mut self, dragged: &str, zone: Zone<String>) -> Vec<UiAct> {
        if zone.kind == Kind::Stay {
            let acts = self.pick(dragged);
            self.win.switch = None;
            return acts;
        }
        let added = self.unpinned(dragged);
        // The only tab: the other pane is a new tab page, on the other side.
        let (target, added, spot) = if zone.target == dragged {
            let Kind::Beside(side) = zone.kind else {
                return Vec::new();
            };
            let blank = self.new_tab(START_PAGE, Place::End, false);
            (added, blank, Spot::Beside(opposite(side)))
        } else if zone.kind == Kind::Replace && self.win.tabs.split_of(&zone.target).is_none() {
            // A lone tab too small to split: the dragged one is shown instead.
            let acts = self.pick(&added);
            self.win.switch = None;
            return acts;
        } else {
            let target = self.unpinned(&zone.target);
            let spot = match zone.kind {
                Kind::Edge(side) => Spot::Edge(side),
                Kind::Beside(side) => Spot::Beside(side),
                Kind::Replace | Kind::Stay => Spot::Beside(Side::Right),
            };
            (target, added, spot)
        };
        let front = if zone.target == dragged {
            target.clone()
        } else {
            added.clone()
        };
        let (area, limits) = (self.split_area(), self.split_limits());
        let done = if zone.kind == Kind::Replace {
            self.win.tabs.split_replace(&target, &added)
        } else {
            self.win.tabs.split_add(&target, &added, spot, area, limits)
        };
        if let Err(why) = done {
            log::info!("no split: {why:?}");
        }
        self.win.full = None;
        let _ = self.pick(&front);
        self.win.switch = None;
        self.sync_panes();
        vec![self.keys_to_front()]
    }

    /// The tab ids in the sidebar's order.
    fn tab_ids(&self) -> Vec<String> {
        self.win.tabs.tabs().iter().map(|t| t.id.clone()).collect()
    }

    /// A tab opened, closed or moved while a tab was pressed (a page's `window.open`, a script's `window.close`, an
    /// extension's `tabs.create`): the carry's lanes and slot are in terms of the old list, so it is cancelled
    /// rather than dropping the tab one slot off (audit 2026-12-06, 46).
    pub(super) fn drag_stale(&self) -> bool {
        self.win.drag.carry().is_some()
            && (self.win.drag_ids.len() != self.win.tabs.len()
                || self
                    .win
                    .tabs
                    .tabs()
                    .iter()
                    .zip(&self.win.drag_ids)
                    .any(|(t, id)| t.id != *id))
    }

    /// The id of the tab being carried along the rows, for their motion.
    pub fn carry_id(&self) -> Option<&str> {
        self.win
            .drag
            .carry()
            .filter(|_| self.dragging())
            .map(|c| c.id.as_str())
    }

    /// A tab is being carried along the rows.
    pub fn dragging(&self) -> bool {
        self.dragging_any()
            && self
                .win
                .carried
                .as_ref()
                .is_none_or(|c| c.over == Over::Sidebar)
    }

    /// A tab is being carried, wherever the pointer is.
    pub fn dragging_any(&self) -> bool {
        self.win.drag.carry().is_some_and(|c| c.live)
    }

    /// A row is held or a gap is: the window's carry timer runs while it is so.
    pub fn holding(&self) -> bool {
        self.win.drag.carry().is_some() || self.win.gap_drag.is_some()
    }

    pub fn gap_held(&self) -> bool {
        self.win.gap_drag.is_some()
    }

    /// The live carry, for the preview and the chip.
    pub fn drag_shown(&self) -> Option<DragShown> {
        let carry = self.win.drag.carry().filter(|c| c.live)?;
        // The tabs changed under it: no preview of a drop that will not happen, though the pointer is still.
        if self.drag_stale() {
            return None;
        }
        let c = self.win.carried.as_ref()?;
        let title = match self.app_page_of(&carry.id) {
            Some(page) => page.title().to_string(),
            None => self.pages.get(&carry.id).map_or(String::new(), tab_title),
        };
        Some(DragShown {
            id: carry.id.clone(),
            title,
            over: c.over,
            preview: c.zone.as_ref().map(|z| {
                let r = z.preview;
                let at = PhysRect {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                };
                (at, z.kind)
            }),
        })
    }

    // ---- the gaps of a split ----

    /// A press on the gap `i` of the split shown (in [`SplitShown::gaps`]' order), the pointer at `(x, y)` (window
    /// client pixels).
    pub fn gap_press(&mut self, i: usize, x: i32, y: i32) {
        self.win.gap_drag = None;
        // An overlay over the page area takes the press itself.
        if self.overlay_open() {
            return;
        }
        let Some(tab) = self.active().map(str::to_string) else {
            return;
        };
        let Some(gap) = self.split_gaps().into_iter().nth(i) else {
            return;
        };
        let (at, from) = match gap.axis {
            SplitAxis::Row => (x, gap.rect.x),
            SplitAxis::Column => (y, gap.rect.y),
        };
        self.win.gap_drag = Some(GapDrag {
            tab,
            path: gap.path,
            index: gap.index,
            axis: gap.axis,
            grab: at - from,
            from,
        });
    }

    /// The held gap follows the pointer; the views follow it live.
    pub fn gap_to(&mut self, x: i32, y: i32) {
        let Some(g) = &self.win.gap_drag else {
            return;
        };
        let at = match g.axis {
            SplitAxis::Row => x,
            SplitAxis::Column => y,
        };
        self.gap_move(at - g.grab);
    }

    /// Puts the held gap's start at `to` (as near as the panes' smallest size allows).
    fn gap_move(&mut self, to: i32) {
        let Some(g) = &self.win.gap_drag else {
            return;
        };
        let (tab, path, index, axis) = (g.tab.clone(), g.path.clone(), g.index, g.axis);
        if self.active() != Some(tab.as_str()) {
            self.win.gap_drag = None;
            return;
        }
        let Some(now) = self
            .split_gaps()
            .into_iter()
            .find(|gap| gap.path == path && gap.index == index)
        else {
            return;
        };
        let start = match axis {
            SplitAxis::Row => now.rect.x,
            SplitAxis::Column => now.rect.y,
        };
        let (area, limits) = (self.split_area(), self.split_limits());
        if self
            .win
            .tabs
            .split_resize(&tab, &path, index, to - start, area, limits)
        {
            self.sync_panes();
        }
    }

    pub fn gap_release(&mut self) {
        self.win.gap_drag = None;
    }

    /// Escape or a lost grab: the gap goes back to where it was taken.
    pub fn gap_cancel(&mut self) {
        if let Some(from) = self.win.gap_drag.as_ref().map(|g| g.from) {
            self.gap_move(from);
        }
        self.win.gap_drag = None;
    }

    /// The double click on the gap `i`: its row or column gets equal sizes.
    pub fn gap_equalize(&mut self, i: usize) {
        self.win.gap_drag = None;
        let Some(tab) = self.active().map(str::to_string) else {
            return;
        };
        let Some(gap) = self.split_gaps().into_iter().nth(i) else {
            return;
        };
        let (area, limits) = (self.split_area(), self.split_limits());
        if self.win.tabs.split_equalize(&tab, &gap.path, area, limits) {
            self.sync_panes();
        }
    }

    /// Escape while a tab or a gap is held. The acts when it cancelled a drag.
    pub(super) fn escape_drag(&mut self) -> Option<Vec<UiAct>> {
        if self.win.gap_drag.is_some() {
            self.gap_cancel();
            return Some(Vec::new());
        }
        if self.dragging_any() {
            return Some(self.drag_cancel());
        }
        None
    }
}
