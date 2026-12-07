//! The terminal dock (plan PR 8, spec section 11): where the terminal panel sits and how the page area and the
//! panel share the space under the address row. Pure: logical pixels in, rectangles out, and the dock's state as
//! `settings.json` keeps it.
//!
//! The panel docks right, bottom or left, with a splitter between it and the page, or it is detached into its own
//! window (the page then keeps the whole area). The page never gets a negative size.
//!
//! A docked panel has a layout mode (PR 26, Max on 2026-12-07): `Fit` (the panel takes layout space, the two
//! rectangles and the splitter tile the area, nothing overlaps) or `Overlay` (the page keeps the whole area and the
//! panel, with its splitter, floats over the page's edge at the same side and size, in a window of its own).

use serde_json::{Value, json};

/// A side of the page area the panel can dock to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Right,
    Bottom,
    Left,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Right, Side::Bottom, Side::Left];

    pub fn word(self) -> &'static str {
        match self {
            Side::Right => "right",
            Side::Bottom => "bottom",
            Side::Left => "left",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Side::ALL.into_iter().find(|s| s.word() == w)
    }

    /// The number the window's `term-side` property takes (0 right, 1 bottom, 2 left).
    pub fn index(self) -> i32 {
        match self {
            Side::Right => 0,
            Side::Bottom => 1,
            Side::Left => 2,
        }
    }

    /// The panel's size runs along x (a side panel's width) rather than y (a bottom panel's height).
    pub fn horizontal(self) -> bool {
        self != Side::Bottom
    }
}

/// Where the panel is: docked to a side, or in its own window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Docked(Side),
    Detached,
}

impl Place {
    pub fn word(self) -> &'static str {
        match self {
            Place::Docked(s) => s.word(),
            Place::Detached => "detached",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        if w == "detached" {
            return Some(Place::Detached);
        }
        Side::from_word(w).map(Place::Docked)
    }
}

/// How a docked panel shares the area with the page (PR 26). A detached panel ignores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The page fits between the panel and the window's edge: nothing overlaps.
    #[default]
    Fit,
    /// The page keeps the whole area; the panel floats over its edge.
    Overlay,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Fit => "fit",
            Mode::Overlay => "overlay",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        match w {
            "fit" => Some(Mode::Fit),
            "overlay" => Some(Mode::Overlay),
            _ => None,
        }
    }
}

/// A box in logical pixels, relative to the area it was cut from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Two boxes share some area (touching edges do not count).
    #[cfg(test)]
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// The splitter's thickness (logical pixels).
pub const SPLITTER: f32 = 5.0;
/// The smallest panel along its size: a side panel's width, a bottom panel's height.
pub const MIN_PANEL_W: f32 = 220.0;
pub const MIN_PANEL_H: f32 = 120.0;
/// The page keeps at least this much along the panel's size, when the area allows it.
pub const MIN_PAGE_W: f32 = 240.0;
pub const MIN_PAGE_H: f32 = 140.0;
/// The first sizes, before the person drags a splitter.
pub const DEFAULT_SIDE: f32 = 460.0;
pub const DEFAULT_BOTTOM: f32 = 300.0;
/// The detached window's first size.
pub const DEFAULT_DETACHED: (f32, f32) = (820.0, 520.0);
/// The largest size remembered (a broken settings file must not ask for a huge panel).
pub const MAX_SIZE: f32 = 8192.0;

/// How the area is shared.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub page: Rect,
    /// None while the panel is closed or detached.
    pub panel: Option<Rect>,
    pub splitter: Option<Rect>,
}

/// The panel's size along its side, kept inside what the area allows: at least the panel's minimum, at most what
/// leaves the page its minimum. When the area cannot give both, the page wins and the panel shrinks (to 0 in a tiny
/// area), so the page is never negative.
pub fn clamp_size(side: Side, area: Rect, size: f32) -> f32 {
    let (extent, min_panel, min_page) = if side.horizontal() {
        (area.w, MIN_PANEL_W, MIN_PAGE_W)
    } else {
        (area.h, MIN_PANEL_H, MIN_PAGE_H)
    };
    let avail = (extent - SPLITTER).max(0.0);
    let size = if size.is_finite() { size } else { min_panel };
    size.max(min_panel).min((avail - min_page).max(0.0))
}

/// Shares `area` between the page and a panel docked to `side` with `size` (clamped first). `side` None: the
/// page has it all.
pub fn layout(area: Rect, side: Option<Side>, size: f32) -> Layout {
    let area = Rect::new(area.x, area.y, area.w.max(0.0), area.h.max(0.0));
    let Some(side) = side else {
        return Layout {
            page: area,
            panel: None,
            splitter: None,
        };
    };
    let size = clamp_size(side, area, size);
    let split_w = if side.horizontal() {
        SPLITTER.min(area.w)
    } else {
        SPLITTER.min(area.h)
    };
    let (page, splitter, panel) = match side {
        Side::Right => {
            let page_w = (area.w - split_w - size).max(0.0);
            (
                Rect::new(area.x, area.y, page_w, area.h),
                Rect::new(area.x + page_w, area.y, split_w, area.h),
                Rect::new(area.x + page_w + split_w, area.y, size, area.h),
            )
        }
        Side::Left => {
            let page_w = (area.w - split_w - size).max(0.0);
            (
                Rect::new(area.x + size + split_w, area.y, page_w, area.h),
                Rect::new(area.x + size, area.y, split_w, area.h),
                Rect::new(area.x, area.y, size, area.h),
            )
        }
        Side::Bottom => {
            let page_h = (area.h - split_w - size).max(0.0);
            (
                Rect::new(area.x, area.y, area.w, page_h),
                Rect::new(area.x, area.y + page_h, area.w, split_w),
                Rect::new(area.x, area.y + page_h + split_w, area.w, size),
            )
        }
    };
    Layout {
        page,
        panel: Some(panel),
        splitter: Some(splitter),
    }
}

/// The size a splitter drag asks for: the size at the press, moved by how far the pointer went (`delta`, along
/// the panel's axis: right and down are positive). A right or bottom panel grows as the splitter moves left or up.
pub fn dragged_size(side: Side, area: Rect, start: f32, delta: f32) -> f32 {
    let wanted = match side {
        Side::Right | Side::Bottom => start - delta,
        Side::Left => start + delta,
    };
    clamp_size(side, area, wanted)
}

/// The part of `page` a panel floating over its `side` edge in `cover` leaves in sight (PR 26: the glow rings that
/// part). Never negative; `cover` outside the page leaves it whole.
pub fn uncovered(page: Rect, side: Side, cover: Rect) -> Rect {
    let (r, b) = (page.x + page.w, page.y + page.h);
    match side {
        Side::Right => {
            let right = cover.x.clamp(page.x, r);
            Rect::new(page.x, page.y, right - page.x, page.h)
        }
        Side::Left => {
            let left = (cover.x + cover.w).clamp(page.x, r);
            Rect::new(left, page.y, r - left, page.h)
        }
        Side::Bottom => {
            let bottom = cover.y.clamp(page.y, b);
            Rect::new(page.x, page.y, page.w, bottom - page.y)
        }
    }
}

/// The dock's state: open or not, where, and the size per side (kept apart, so a move to the bottom and back finds
/// the width it had). Saved in `settings.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Dock {
    pub open: bool,
    pub place: Place,
    /// The side a detached panel goes back to (the last side it was docked to).
    pub last_side: Side,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    pub detached: (f32, f32),
    /// Fit or overlay, for every side (PR 26).
    pub mode: Mode,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            open: false,
            mode: Mode::Fit,
            place: Place::Docked(Side::Bottom),
            last_side: Side::Bottom,
            right: DEFAULT_SIDE,
            bottom: DEFAULT_BOTTOM,
            left: DEFAULT_SIDE,
            detached: DEFAULT_DETACHED,
        }
    }
}

impl Dock {
    pub fn size(&self, side: Side) -> f32 {
        match side {
            Side::Right => self.right,
            Side::Bottom => self.bottom,
            Side::Left => self.left,
        }
    }

    pub fn set_size(&mut self, side: Side, size: f32) {
        let size = size.clamp(0.0, MAX_SIZE);
        match side {
            Side::Right => self.right = size,
            Side::Bottom => self.bottom = size,
            Side::Left => self.left = size,
        }
    }

    /// The side the panel shows at now, in either mode: None while closed or detached.
    pub fn edge_side(&self) -> Option<Side> {
        match (self.open, self.place) {
            (true, Place::Docked(s)) => Some(s),
            _ => None,
        }
    }

    /// The side the panel takes layout space on now: None while closed, detached or floating over the page.
    pub fn docked_side(&self) -> Option<Side> {
        self.edge_side().filter(|_| self.mode == Mode::Fit)
    }

    /// The side the panel floats over the page at now (overlay mode): None while closed, detached or fitted.
    pub fn overlay_side(&self) -> Option<Side> {
        self.edge_side().filter(|_| self.mode == Mode::Overlay)
    }

    /// The page area shared out as the dock stands now. In overlay mode the page keeps `area` whole, and the panel
    /// and the splitter are the boxes fit mode would give them (so a switch keeps the size), over the page.
    pub fn layout(&self, area: Rect) -> Layout {
        let side = self.edge_side();
        let l = layout(area, side, side.map_or(0.0, |s| self.size(s)));
        if self.overlay_side().is_some() {
            return Layout {
                page: Rect::new(area.x, area.y, area.w.max(0.0), area.h.max(0.0)),
                ..l
            };
        }
        l
    }

    /// The floating panel's window box over `area` (the page's area): the panel and its splitter together, the
    /// splitter at the side that faces the page. None unless the panel floats now.
    pub fn overlay_box(&self, area: Rect) -> Option<Rect> {
        self.overlay_side()?;
        let l = self.layout(area);
        let (p, s) = (l.panel?, l.splitter?);
        let x = p.x.min(s.x);
        let y = p.y.min(s.y);
        let r = (p.x + p.w).max(s.x + s.w);
        let b = (p.y + p.h).max(s.y + s.h);
        Some(Rect::new(x, y, r - x, b - y))
    }

    /// Moves the panel (it opens too). Docking remembers the side for a later re-dock.
    pub fn move_to(&mut self, place: Place) {
        if let Place::Docked(s) = place {
            self.last_side = s;
        }
        self.place = place;
        self.open = true;
    }

    /// The detached window was closed: the panel goes back to its last side, hidden (spec section 11).
    pub fn detached_closed(&mut self) {
        self.place = Place::Docked(self.last_side);
        self.open = false;
    }

    /// The settings file's `terminal` object.
    pub fn to_json(&self) -> Value {
        json!({
            "open": self.open,
            "place": self.place.word(),
            "last_side": self.last_side.word(),
            "right": self.right,
            "bottom": self.bottom,
            "left": self.left,
            "detached": [self.detached.0, self.detached.1],
            "layout": self.mode.word(),
        })
    }

    /// The dock a settings file's `terminal` object holds; anything missing or wrong keeps its default. A panel is
    /// never open at start (nothing terminal-related starts before the person opens it).
    pub fn from_json(v: &Value) -> Self {
        let mut d = Dock::default();
        let size = |key: &str, default: f32| {
            v[key]
                .as_f64()
                .map(|f| f as f32)
                .filter(|f| f.is_finite() && *f > 0.0)
                .map_or(default, |f| f.min(MAX_SIZE))
        };
        d.right = size("right", d.right);
        d.bottom = size("bottom", d.bottom);
        d.left = size("left", d.left);
        if let Some(m) = v["layout"].as_str().and_then(Mode::from_word) {
            d.mode = m;
        }
        if let Some(s) = v["last_side"].as_str().and_then(Side::from_word) {
            d.last_side = s;
        }
        if let Some(p) = v["place"].as_str().and_then(Place::from_word) {
            d.place = p;
            if let Place::Docked(s) = p {
                d.last_side = s;
            }
        }
        if let Some([w, h]) = v["detached"].as_array().map(Vec::as_slice).and_then(|a| {
            let w = a.first()?.as_f64()? as f32;
            let h = a.get(1)?.as_f64()? as f32;
            Some([w, h])
        }) && w.is_finite()
            && h.is_finite()
            && w >= 200.0
            && h >= 120.0
        {
            d.detached = (w.min(MAX_SIZE), h.min(MAX_SIZE));
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 224.0,
        y: 40.0,
        w: 956.0,
        h: 740.0,
    };

    fn tiles(l: &Layout, area: Rect) {
        let panel = l.panel.expect("a panel");
        let split = l.splitter.expect("a splitter");
        for r in [l.page, panel, split] {
            assert!(r.w >= 0.0 && r.h >= 0.0, "no negative box: {r:?}");
            assert!(r.x >= area.x && r.y >= area.y, "inside the area: {r:?}");
            assert!(
                r.x + r.w <= area.x + area.w + 0.01,
                "inside the area: {r:?}"
            );
            assert!(
                r.y + r.h <= area.y + area.h + 0.01,
                "inside the area: {r:?}"
            );
        }
        assert!(!l.page.overlaps(&panel), "{l:?}");
        assert!(!l.page.overlaps(&split), "{l:?}");
        assert!(!panel.overlaps(&split), "{l:?}");
        let sum = l.page.w * l.page.h + panel.w * panel.h + split.w * split.h;
        assert!(
            (sum - area.w * area.h).abs() < 1.0,
            "the three tile the area"
        );
    }

    #[test]
    fn a_closed_panel_leaves_the_page_the_whole_area() {
        let l = layout(AREA, None, 400.0);
        assert_eq!(l.page, AREA);
        assert_eq!(l.panel, None);
        assert_eq!(l.splitter, None);
    }

    #[test]
    fn each_side_puts_the_panel_on_that_side_and_tiles_the_area() {
        let r = layout(AREA, Some(Side::Right), 400.0);
        tiles(&r, AREA);
        let p = r.panel.unwrap();
        assert_eq!(p.w, 400.0);
        assert_eq!(p.x + p.w, AREA.x + AREA.w);
        assert_eq!(r.page.x, AREA.x);

        let l = layout(AREA, Some(Side::Left), 400.0);
        tiles(&l, AREA);
        let p = l.panel.unwrap();
        assert_eq!((p.x, p.w), (AREA.x, 400.0));
        assert_eq!(l.page.x + l.page.w, AREA.x + AREA.w);

        let b = layout(AREA, Some(Side::Bottom), 300.0);
        tiles(&b, AREA);
        let p = b.panel.unwrap();
        assert_eq!((p.h, p.w), (300.0, AREA.w));
        assert_eq!(p.y + p.h, AREA.y + AREA.h);
        assert_eq!(b.page.y, AREA.y);
        assert_eq!(b.page.h, AREA.h - 300.0 - SPLITTER);
    }

    #[test]
    fn the_sizes_keep_their_minimums() {
        // Too small a panel grows to its minimum; too big leaves the page its minimum.
        assert_eq!(clamp_size(Side::Right, AREA, 10.0), MIN_PANEL_W);
        assert_eq!(
            clamp_size(Side::Right, AREA, 5000.0),
            AREA.w - SPLITTER - MIN_PAGE_W
        );
        assert_eq!(clamp_size(Side::Bottom, AREA, 10.0), MIN_PANEL_H);
        assert_eq!(
            clamp_size(Side::Bottom, AREA, 5000.0),
            AREA.h - SPLITTER - MIN_PAGE_H
        );
        assert_eq!(clamp_size(Side::Left, AREA, f32::NAN), MIN_PANEL_W);
    }

    #[test]
    fn the_page_is_never_negative_in_a_tiny_area() {
        for (w, h) in [
            (0.0, 0.0),
            (3.0, 2.0),
            (100.0, 50.0),
            (300.0, 200.0),
            (-5.0, -5.0),
        ] {
            let area = Rect::new(0.0, 0.0, w, h);
            for side in Side::ALL {
                for size in [0.0, 50.0, 400.0, 1e9] {
                    let l = layout(area, Some(side), size);
                    let p = l.panel.unwrap();
                    for r in [l.page, p, l.splitter.unwrap()] {
                        assert!(r.w >= 0.0 && r.h >= 0.0, "{side:?} {w}x{h} {size}: {l:?}");
                    }
                    assert!(!l.page.overlaps(&p));
                }
            }
        }
        // The page wins its minimum before the panel gets its own.
        let area = Rect::new(0.0, 0.0, 300.0, 400.0);
        let l = layout(area, Some(Side::Right), 400.0);
        assert_eq!(l.page.w, MIN_PAGE_W);
        assert_eq!(l.panel.unwrap().w, 300.0 - SPLITTER - MIN_PAGE_W);
    }

    #[test]
    fn a_splitter_drag_grows_the_panel_towards_the_page() {
        // A right panel grows as the splitter moves left (a negative delta), a left one as it moves right.
        assert_eq!(dragged_size(Side::Right, AREA, 400.0, -50.0), 450.0);
        assert_eq!(dragged_size(Side::Left, AREA, 400.0, -50.0), 350.0);
        assert_eq!(dragged_size(Side::Bottom, AREA, 300.0, 40.0), 260.0);
        // Never past the limits.
        assert_eq!(dragged_size(Side::Left, AREA, 400.0, -1000.0), MIN_PANEL_W);
    }

    #[test]
    fn the_dock_moves_detaches_and_comes_back_hidden() {
        let mut d = Dock::default();
        assert!(!d.open);
        assert_eq!(d.docked_side(), None);
        d.move_to(Place::Docked(Side::Right));
        assert_eq!(d.docked_side(), Some(Side::Right));
        d.move_to(Place::Detached);
        assert!(d.open);
        assert_eq!(d.docked_side(), None, "a detached panel takes no space");
        assert_eq!(d.layout(AREA).page, AREA);
        d.detached_closed();
        assert_eq!(d.place, Place::Docked(Side::Right));
        assert!(!d.open);
    }

    #[test]
    fn each_side_keeps_its_own_size() {
        let mut d = Dock::default();
        d.set_size(Side::Right, 500.0);
        d.set_size(Side::Bottom, 222.0);
        d.move_to(Place::Docked(Side::Bottom));
        d.move_to(Place::Docked(Side::Right));
        assert_eq!(d.size(Side::Right), 500.0);
        assert_eq!(d.size(Side::Bottom), 222.0);
        d.set_size(Side::Left, 1e12);
        assert_eq!(d.size(Side::Left), MAX_SIZE);
    }

    #[test]
    fn overlay_keeps_the_page_whole_and_floats_the_panel_at_the_same_size() {
        for side in Side::ALL {
            let mut d = Dock::default();
            d.move_to(Place::Docked(side));
            d.set_size(side, 400.0);
            let fit = d.layout(AREA);
            tiles(&fit, AREA);
            assert_eq!(d.docked_side(), Some(side));
            assert_eq!(d.overlay_box(AREA), None, "fit mode floats nothing");

            d.mode = Mode::Overlay;
            assert_eq!(
                d.docked_side(),
                None,
                "{side:?}: a floating panel takes no space"
            );
            assert_eq!(d.overlay_side(), Some(side));
            assert_eq!(d.edge_side(), Some(side));
            let over = d.layout(AREA);
            assert_eq!(over.page, AREA, "{side:?}: the page keeps the whole area");
            assert_eq!(over.panel, fit.panel, "{side:?}: the same panel box");
            let b = d.overlay_box(AREA).expect("a floating box");
            let p = fit.panel.unwrap();
            let s = fit.splitter.unwrap();
            // The box is the panel and its splitter, inside the page, at the page's edge on that side.
            assert!((b.w * b.h - (p.w * p.h + s.w * s.h)).abs() < 0.5, "{b:?}");
            assert!(b.x >= AREA.x && b.y >= AREA.y);
            assert!(b.x + b.w <= AREA.x + AREA.w + 0.01 && b.y + b.h <= AREA.y + AREA.h + 0.01);
            match side {
                Side::Right => {
                    assert_eq!(b.x + b.w, AREA.x + AREA.w);
                    assert_eq!((b.w, b.h), (400.0 + SPLITTER, AREA.h));
                }
                Side::Left => {
                    assert_eq!(b.x, AREA.x);
                    assert_eq!((b.w, b.h), (400.0 + SPLITTER, AREA.h));
                }
                Side::Bottom => {
                    assert_eq!(b.y + b.h, AREA.y + AREA.h);
                    assert_eq!((b.w, b.h), (AREA.w, 400.0 + SPLITTER));
                }
            }
            // The page left in sight is the rest, on the other side.
            let seen = uncovered(AREA, side, b);
            assert!(!seen.overlaps(&b), "{side:?}: {seen:?} {b:?}");
            assert!((seen.w * seen.h + b.w * b.h - AREA.w * AREA.h).abs() < 1.0);

            // Detached and closed panels float nothing.
            d.move_to(Place::Detached);
            assert_eq!(d.overlay_box(AREA), None);
            assert_eq!(d.layout(AREA).page, AREA);
            d.move_to(Place::Docked(side));
            d.open = false;
            assert_eq!(d.overlay_box(AREA), None);
        }
    }

    #[test]
    fn uncovered_never_goes_negative() {
        let page = Rect::new(10.0, 10.0, 100.0, 50.0);
        let far = Rect::new(500.0, 500.0, 10.0, 10.0);
        assert_eq!(uncovered(page, Side::Right, far), page);
        assert_eq!(uncovered(page, Side::Bottom, far), page);
        let all = Rect::new(-100.0, -100.0, 1000.0, 1000.0);
        let r = uncovered(page, Side::Left, all);
        assert!(r.w >= 0.0 && r.h >= 0.0, "{r:?}");
        assert_eq!(uncovered(page, Side::Right, all).w, 0.0);
    }

    #[test]
    fn the_layout_mode_is_saved_and_a_broken_one_is_fit() {
        let d = Dock {
            mode: Mode::Overlay,
            ..Dock::default()
        };
        let v = d.to_json();
        assert_eq!(v["layout"], "overlay");
        assert_eq!(Dock::from_json(&v).mode, Mode::Overlay);
        assert_eq!(Dock::from_json(&json!({"layout": "float"})).mode, Mode::Fit);
        assert_eq!(Dock::from_json(&json!({})).mode, Mode::Fit);
        assert_eq!(Mode::from_word("fit"), Some(Mode::Fit));
    }

    #[test]
    fn the_settings_round_trip_and_a_broken_one_keeps_the_defaults() {
        let mut d = Dock::default();
        d.move_to(Place::Docked(Side::Left));
        d.set_size(Side::Left, 333.0);
        d.detached = (900.0, 600.0);
        let back = Dock::from_json(&d.to_json());
        assert_eq!(back.place, Place::Docked(Side::Left));
        assert_eq!(back.left, 333.0);
        assert_eq!(back.detached, (900.0, 600.0));
        assert!(!back.open, "a start never opens the panel by itself");

        let broken = Dock::from_json(&json!({
            "place": "up",
            "right": -4,
            "bottom": "big",
            "detached": [1, 2],
        }));
        assert_eq!(broken.place, Dock::default().place);
        assert_eq!(broken.right, DEFAULT_SIDE);
        assert_eq!(broken.bottom, DEFAULT_BOTTOM);
        assert_eq!(broken.detached, DEFAULT_DETACHED);
        assert_eq!(Dock::from_json(&Value::Null), Dock::default());
    }
}
