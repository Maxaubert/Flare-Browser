//! The foot dock's items (Max, 2026-12-17: "make them opaque and rainbow; the colour follows the place, not the item;
//! let me add and remove items; what the dock holds is not in the top toolbar").
//!
//! The pure side of the dock (pick 9.16D, `FootDock` in `ui/sidebar.slint`): which tools it holds and in what order
//! ([`DockList`], kept in `settings.json` under [`KEY`]), the rainbow that spans the row whatever its length
//! ([`rainbow`], [`ink_for`]), and which tool is shown where ([`in_toolbar`]: every tool is in exactly one place).
//! The window side is `foot_dock_glue.rs`.

use serde_json::{Value, json};

/// The `settings.json` key: `{"items": ["settings", "history", ...]}`.
pub const KEY: &str = "foot_dock";

/// The most tiles the dock draws: the tools, none of them twice.
#[cfg(test)]
pub const MAX_TILES: usize = Item::ALL.len();

/// With fewer items than this (and a tool left out) the dock ends with a "+" tile.
pub const PLUS_BELOW: usize = 6;

/// A tool the dock can hold. The number (`kind`) is what the Slint side knows it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Settings,
    History,
    Downloads,
    Shield,
    Terminal,
    Collapse,
    Extensions,
}

impl Item {
    /// Every tool, in the order the Add menu lists them.
    pub const ALL: [Item; 7] = [
        Item::Settings,
        Item::History,
        Item::Downloads,
        Item::Shield,
        Item::Terminal,
        Item::Collapse,
        Item::Extensions,
    ];

    /// The dock's first list: what it held before the list was settable.
    pub const DEFAULT: [Item; 6] = [
        Item::Settings,
        Item::History,
        Item::Downloads,
        Item::Shield,
        Item::Terminal,
        Item::Collapse,
    ];

    /// The word kept in `settings.json`.
    pub fn id(self) -> &'static str {
        match self {
            Item::Settings => "settings",
            Item::History => "history",
            Item::Downloads => "downloads",
            Item::Shield => "shield",
            Item::Terminal => "terminal",
            Item::Collapse => "collapse",
            Item::Extensions => "extensions",
        }
    }

    pub fn from_id(id: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.id() == id)
    }

    /// The number the window knows it by (its place in [`Item::ALL`]).
    pub fn kind(self) -> i32 {
        Item::ALL.iter().position(|i| *i == self).unwrap_or(0) as i32
    }

    pub fn from_kind(kind: i32) -> Option<Item> {
        usize::try_from(kind)
            .ok()
            .and_then(|k| Item::ALL.get(k).copied())
    }

    /// The row of the Add menu.
    pub fn add_label(self) -> &'static str {
        match self {
            Item::Settings => "Add Settings to the dock",
            Item::History => "Add History to the dock",
            Item::Downloads => "Add Downloads to the dock",
            Item::Shield => "Add Ad blocking to the dock",
            Item::Terminal => "Add Terminal to the dock",
            Item::Collapse => "Add Collapse sidebar to the dock",
            Item::Extensions => "Add Extensions to the dock",
        }
    }
}

/// The tools in the dock, in order, none twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockList(Vec<Item>);

impl Default for DockList {
    fn default() -> Self {
        Self(Item::DEFAULT.to_vec())
    }
}

impl DockList {
    pub fn new(items: &[Item]) -> Self {
        let mut l = Vec::new();
        for i in items {
            if !l.contains(i) {
                l.push(*i);
            }
        }
        Self(l)
    }

    pub fn items(&self) -> &[Item] {
        &self.0
    }

    pub fn has(&self, item: Item) -> bool {
        self.0.contains(&item)
    }

    pub fn position(&self, item: Item) -> Option<usize> {
        self.0.iter().position(|i| *i == item)
    }

    /// The list `settings.json`'s value holds. A missing, broken or hand-made value is the default list; unknown and
    /// repeated ids are dropped; an empty list stays empty (the dock then shows only its "+" tile). A list with
    /// entries of which none is known (a newer build's) is the default, not an empty dock.
    pub fn from_json(v: &Value) -> Self {
        let Some(list) = v["items"].as_array() else {
            return Self::default();
        };
        let known: Vec<Item> = list
            .iter()
            .filter_map(|x| x.as_str().and_then(Item::from_id))
            .collect();
        if known.is_empty() && !list.is_empty() {
            return Self::default();
        }
        Self::new(&known)
    }

    pub fn to_json(&self) -> Value {
        json!({"items": self.0.iter().map(|i| i.id()).collect::<Vec<_>>()})
    }

    /// Puts `item` at the end. False when it is there already.
    pub fn add(&mut self, item: Item) -> bool {
        if self.has(item) {
            return false;
        }
        self.0.push(item);
        true
    }

    /// Takes `item` out. False when it was not there.
    pub fn remove(&mut self, item: Item) -> bool {
        let Some(at) = self.position(item) else {
            return false;
        };
        self.0.remove(at);
        true
    }

    /// Moves `item` one place left (`-1`) or right (`1`). False at the end of the row.
    pub fn shift(&mut self, item: Item, by: i32) -> bool {
        let Some(at) = self.position(item) else {
            return false;
        };
        let to = at as i32 + by.signum();
        if to < 0 || to >= self.0.len() as i32 {
            return false;
        }
        self.0.swap(at, to as usize);
        true
    }

    /// The tools that are not in the dock, in the Add menu's order.
    pub fn addable(&self) -> Vec<Item> {
        Item::ALL.into_iter().filter(|i| !self.has(*i)).collect()
    }

    /// Whether the row ends with a "+" tile: there is room (short of [`PLUS_BELOW`]) and something to add.
    pub fn plus_tile(&self) -> bool {
        self.0.len() < PLUS_BELOW && !self.addable().is_empty()
    }
}

/// The dock list as `settings.json` at `file` holds it.
pub fn read(file: &std::path::Path) -> DockList {
    DockList::from_json(&crate::settings_file::read(file).get(KEY))
}

/// Writes it to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, l: &DockList) -> Result<(), String> {
    crate::settings_file::update(file, KEY, l.to_json())
}

/// Where a tool is shown: its place in the window is never two at once (the dock's and the toolbar's).
/// `dock_visible`: the window's look has the dock (the new looks; Classic keeps its rows and its toolbar).
/// Settings and Collapse have no ToolRow button of their own when they are in the dock: Settings goes back to the
/// toolbar (a cog), Collapse stays in the row beside the navigation (pick 17E, not a tool of the toolbar).
pub fn in_toolbar(item: Item, list: &DockList, dock_visible: bool, pinned: bool) -> bool {
    let docked = dock_visible && list.has(item);
    match item {
        // Pinnable tools: the toolbar's pin counts (the dock holding the tool hides its button).
        Item::Downloads | Item::Terminal => pinned && !docked,
        // Tools only the dock and the toolbar show.
        Item::Settings | Item::History | Item::Shield | Item::Extensions => dock_visible && !docked,
        Item::Collapse => false,
    }
}

// ---- The rainbow -------------------------------------------------------------------------------------------------

/// The hue (degrees) of the row's first tile: a red that leans to orange.
pub const HUE_FIRST: f32 = 6.0;
/// The hue of its last tile: a violet.
pub const HUE_LAST: f32 = 282.0;
const SAT: f32 = 0.82;
const LIGHT: f32 = 0.52;

/// The hue of tile `i` of `n`: the row always spans the whole rainbow, evenly. One tile is the first hue.
pub fn hue(i: usize, n: usize) -> f32 {
    if n <= 1 {
        HUE_FIRST
    } else {
        HUE_FIRST + (HUE_LAST - HUE_FIRST) * i as f32 / (n - 1) as f32
    }
}

fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// The colours of `n` tiles, in order.
pub fn rainbow(n: usize) -> Vec<[u8; 3]> {
    (0..n).map(|i| hsl(hue(i, n), SAT, LIGHT)).collect()
}

/// The glyph colour on dark tiles and on light ones.
pub const INK_LIGHT: [u8; 3] = [255, 255, 255];
pub const INK_DARK: [u8; 3] = [0, 0, 0];

fn lin(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
pub fn luminance(c: [u8; 3]) -> f64 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The glyph colour for a tile: white or black, whichever reads better on it.
pub fn ink_for(tile: [u8; 3]) -> [u8; 3] {
    if contrast(tile, INK_LIGHT) >= contrast(tile, INK_DARK) {
        INK_LIGHT
    } else {
        INK_DARK
    }
}

/// One tile as the window draws it: the tool's number (`-1`: the "+" tile) and its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileSpec {
    pub kind: i32,
    pub rgb: [u8; 3],
    pub ink: [u8; 3],
}

/// The dock's tiles for `list`: its items in the rainbow by place, then the "+" tile when there is one. The "+" tile
/// is not an item: it has no hue and takes no share of the rainbow.
pub fn tiles(list: &DockList) -> Vec<TileSpec> {
    let colours = rainbow(list.items().len());
    let mut out: Vec<TileSpec> = list
        .items()
        .iter()
        .zip(colours)
        .map(|(i, rgb)| TileSpec {
            kind: i.kind(),
            rgb,
            ink: ink_for(rgb),
        })
        .collect();
    if list.plus_tile() || list.items().is_empty() {
        out.push(TileSpec {
            kind: -1,
            rgb: PLUS_RGB,
            ink: PLUS_INK,
        });
    }
    out
}

/// The "+" tile: a quiet grey, opaque, apart from the rainbow.
pub const PLUS_RGB: [u8; 3] = [0x55, 0x58, 0x60];
pub const PLUS_INK: [u8; 3] = [255, 255, 255];

/// The tiles as the window takes them.
pub fn slint_tiles(list: &DockList) -> Vec<crate::DockTile> {
    let c = |v: [u8; 3]| slint::Color::from_rgb_u8(v[0], v[1], v[2]);
    tiles(list)
        .into_iter()
        .map(|t| crate::DockTile {
            kind: t.kind,
            colour: c(t.rgb),
            ink: c(t.ink),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rainbow_spans_the_whole_row_evenly_for_every_count() {
        for n in 1..=MAX_TILES {
            let hues: Vec<f32> = (0..n).map(|i| hue(i, n)).collect();
            assert_eq!(hues[0], HUE_FIRST, "{n}");
            if n > 1 {
                assert!((hues[n - 1] - HUE_LAST).abs() < 1e-3, "{n}: {hues:?}");
                let step = (HUE_LAST - HUE_FIRST) / (n - 1) as f32;
                assert!(
                    hues.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-3),
                    "{n}: {hues:?}"
                );
            }
            assert_eq!(rainbow(n).len(), n);
        }
        // Three tiles: the red end, the middle, the violet end.
        assert_eq!(
            (hue(0, 3), hue(1, 3), hue(2, 3)),
            (6.0, 144.0, 282.0),
            "three tiles"
        );
        // A tile's colour follows its place: the middle of three is the first of nothing else.
        assert_ne!(rainbow(3)[1], rainbow(7)[1]);
        assert_eq!(rainbow(3)[0], rainbow(7)[0]);
        assert_eq!(rainbow(3)[2], rainbow(7)[6]);
    }

    #[test]
    fn an_added_or_removed_item_shifts_every_colour_to_keep_the_spread() {
        let mut l = DockList::new(&[Item::Settings, Item::History, Item::Shield]);
        let before: Vec<[u8; 3]> = tiles(&l).iter().map(|t| t.rgb).collect();
        l.add(Item::Terminal);
        let after: Vec<[u8; 3]> = tiles(&l)
            .iter()
            .filter(|t| t.kind >= 0)
            .map(|t| t.rgb)
            .collect();
        assert_eq!(after.len(), 4);
        assert_eq!(after[0], before[0]);
        assert_eq!(after[3], rainbow(2)[1]);
        assert!(after[1] != before[1] && after[2] != before[2], "{after:?}");
        l.remove(Item::History);
        let back: Vec<[u8; 3]> = tiles(&l)
            .iter()
            .filter(|t| t.kind >= 0)
            .map(|t| t.rgb)
            .collect();
        assert_eq!(back, rainbow(3));
    }

    #[test]
    fn the_glyph_reads_on_every_tile() {
        for n in 1..=MAX_TILES {
            for (i, c) in rainbow(n).into_iter().enumerate() {
                let ink = ink_for(c);
                let k = contrast(c, ink);
                assert!(k >= 4.5, "{n} tiles, tile {i} {c:?}: {ink:?} has {k:.2}");
            }
        }
        // The best of white and black is at least 4.58 on any colour; every hue of the rainbow holds it.
        for h in 0..=282 {
            let c = hsl(h as f32, SAT, LIGHT);
            assert!(contrast(c, ink_for(c)) >= 4.5, "hue {h}: {c:?}");
        }
        assert!(contrast(PLUS_RGB, PLUS_INK) >= 4.5);
        assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-9);
        // Both inks are in use across the rainbow (the yellows and greens take the dark one).
        let inks: Vec<[u8; 3]> = rainbow(7).into_iter().map(ink_for).collect();
        assert!(
            inks.contains(&INK_DARK) && inks.contains(&INK_LIGHT),
            "{inks:?}"
        );
    }

    #[test]
    fn the_list_round_trips_and_reads_what_is_broken_as_the_default() {
        let l = DockList::new(&[Item::Terminal, Item::Settings, Item::Extensions]);
        assert_eq!(DockList::from_json(&l.to_json()), l);
        assert_eq!(DockList::from_json(&Value::Null), DockList::default());
        assert_eq!(
            DockList::from_json(&json!({"items": "no"})),
            DockList::default()
        );
        assert_eq!(
            DockList::from_json(&json!({"other": 1})),
            DockList::default()
        );
        assert_eq!(DockList::default().items(), Item::DEFAULT);
        // Unknown and repeated ids are dropped, the order of the rest kept.
        assert_eq!(
            DockList::from_json(&json!({"items": ["history", "bogus", 7, "history", "shield"]}))
                .items(),
            [Item::History, Item::Shield]
        );
        // Empty stays empty (only the "+" tile); none known is the default.
        assert!(
            DockList::from_json(&json!({"items": []}))
                .items()
                .is_empty()
        );
        assert_eq!(
            DockList::from_json(&json!({"items": ["a", "b"]})),
            DockList::default()
        );
        for i in Item::ALL {
            assert_eq!(Item::from_id(i.id()), Some(i));
            assert_eq!(Item::from_kind(i.kind()), Some(i));
        }
        assert_eq!(Item::from_kind(-1), None);
        assert_eq!(Item::from_kind(99), None);
    }

    #[test]
    fn the_list_is_saved_beside_the_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal": {"place": "left"}}"#).unwrap();
        assert_eq!(read(&f), DockList::default(), "no key: the default");
        let l = DockList::new(&[Item::Shield, Item::Settings]);
        save(&f, &l).unwrap();
        assert_eq!(read(&f), l);
        assert_eq!(
            crate::settings_file::read(&f).get("terminal"),
            json!({"place": "left"})
        );
        let none = DockList::new(&[]);
        save(&f, &none).unwrap();
        assert_eq!(read(&f), none);
    }

    #[test]
    fn add_remove_and_move_keep_each_tool_once() {
        let mut l = DockList::default();
        assert!(!l.add(Item::Shield));
        assert!(l.add(Item::Extensions));
        assert_eq!(l.items().len(), 7);
        assert!(l.addable().is_empty() && !l.plus_tile());
        assert!(l.remove(Item::History));
        assert!(!l.remove(Item::History));
        assert_eq!(l.addable(), [Item::History]);
        assert!(l.plus_tile() == (l.items().len() < PLUS_BELOW));
        assert!(!l.shift(Item::Settings, -1), "the first stays first");
        assert!(l.shift(Item::Settings, 1));
        assert_eq!(l.items()[0], Item::Downloads);
        assert_eq!(l.items()[1], Item::Settings);
        assert!(!l.shift(Item::Extensions, 1), "the last stays last");
        assert!(!l.shift(Item::History, 1), "a tool that is not there");
        // The "+" tile: for a short list, and alone for an empty one.
        let three = DockList::new(&[Item::Settings, Item::Shield, Item::Terminal]);
        let t = tiles(&three);
        assert_eq!(t.len(), 4);
        assert_eq!(t[3].kind, -1);
        let empty = tiles(&DockList::new(&[]));
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].kind, -1);
        // Six items: no "+" tile (the row is as it was).
        assert_eq!(tiles(&DockList::default()).len(), 6);
        assert!(tiles(&DockList::default()).iter().all(|t| t.kind >= 0));
    }

    #[test]
    fn every_tool_is_in_exactly_one_place() {
        // With the dock shown, a tool is in the dock or in the toolbar, never both and never neither (Collapse is
        // the navigation's own button, so the dock is its only tool place).
        let lists = [
            DockList::default(),
            DockList::new(&[]),
            DockList::new(&[Item::Settings]),
            DockList::new(&Item::ALL),
            DockList::new(&[Item::Downloads, Item::Terminal, Item::Extensions]),
        ];
        for l in &lists {
            for i in Item::ALL {
                let docked = l.has(i);
                let bar = in_toolbar(i, l, true, true);
                if i == Item::Collapse {
                    assert!(!bar, "{i:?}");
                } else {
                    assert!(docked ^ bar, "{i:?} in {l:?}: dock {docked}, toolbar {bar}");
                }
            }
        }
        // By default the tools the dock holds today are not in the toolbar.
        let d = DockList::default();
        assert!(!in_toolbar(Item::Downloads, &d, true, true));
        assert!(!in_toolbar(Item::Terminal, &d, true, true));
        assert!(in_toolbar(Item::Extensions, &d, true, true));
        // Removed from the dock, a tool is back in the toolbar.
        let mut l = DockList::default();
        l.remove(Item::Downloads);
        l.remove(Item::Settings);
        assert!(in_toolbar(Item::Downloads, &l, true, true));
        assert!(in_toolbar(Item::Settings, &l, true, true));
        // A pin that is off keeps a pinnable tool out of the toolbar.
        assert!(!in_toolbar(Item::Downloads, &l, true, false));
        // Classic has no dock: its toolbar is what it was (Downloads and Terminal by their pins, nothing else).
        for i in Item::ALL {
            let bar = in_toolbar(i, &d, false, true);
            assert_eq!(bar, matches!(i, Item::Downloads | Item::Terminal), "{i:?}");
        }
    }
}
