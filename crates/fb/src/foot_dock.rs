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

/// Written with the list (`"v"`). A saved list from before Bookmarks had its own tile (no mark) gets it once; a
/// marked one is taken as it is, so a removed tile stays removed.
const VERSION: u64 = 2;

/// The most tiles the dock draws: the tools, none of them twice.
#[cfg(test)]
pub const MAX_TILES: usize = Item::ALL.len();

/// With fewer items than this (and a tool left out) the dock ends with a "+" tile.
pub const PLUS_BELOW: usize = Item::ALL.len();

/// A tool the dock can hold. The number (`kind`) is what the Slint side knows it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Settings,
    History,
    Downloads,
    Shield,
    Terminal,
    Extensions,
    /// Declared last so the other tools keep their numbers (the Slint side knows them by those).
    Bookmarks,
}

impl Item {
    /// Every tool, in the order the Add menu lists them.
    pub const ALL: [Item; 7] = [
        Item::Settings,
        Item::History,
        Item::Bookmarks,
        Item::Downloads,
        Item::Shield,
        Item::Terminal,
        Item::Extensions,
    ];

    /// The dock's first list. Extensions stands where Collapse sidebar stood until 2026-12-18 (Max).
    pub const DEFAULT: [Item; 7] = [
        Item::Settings,
        Item::History,
        Item::Bookmarks,
        Item::Downloads,
        Item::Shield,
        Item::Terminal,
        Item::Extensions,
    ];

    /// The word kept in `settings.json`.
    pub fn id(self) -> &'static str {
        match self {
            Item::Settings => "settings",
            Item::History => "history",
            Item::Downloads => "downloads",
            Item::Shield => "shield",
            Item::Terminal => "terminal",
            Item::Extensions => "extensions",
            Item::Bookmarks => "bookmarks",
        }
    }

    pub fn from_id(id: &str) -> Option<Item> {
        // Collapse sidebar left the dock (Max, 2026-12-18; the top row has its button): a saved list that holds it
        // gets Extensions in that place (a repeat is dropped, as any).
        if id == "collapse" {
            return Some(Item::Extensions);
        }
        Item::ALL.into_iter().find(|i| i.id() == id)
    }

    /// The number the window knows it by (its place in the declaration, not in [`Item::ALL`]).
    pub fn kind(self) -> i32 {
        self as i32
    }

    pub fn from_kind(kind: i32) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.kind() == kind)
    }

    /// The tool's short name: its tooltip in the dock (`FootDock.label-of` says the same).
    #[cfg(test)]
    pub fn name(self) -> &'static str {
        &self.add_label()["Add ".len()..]
    }

    /// The row of the Add menu.
    pub fn add_label(self) -> &'static str {
        match self {
            Item::Settings => "Add Settings",
            Item::History => "Add History",
            Item::Downloads => "Add Downloads",
            Item::Shield => "Add Shield",
            Item::Terminal => "Add Terminal",
            Item::Extensions => "Add Extensions",
            Item::Bookmarks => "Add Bookmarks",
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
        let mut out = Self::new(&known);
        if v["v"].as_u64().unwrap_or(0) < VERSION && !out.has(Item::Bookmarks) {
            // Beside History, else at the end.
            let at = out.position(Item::History).map_or(out.0.len(), |h| h + 1);
            out.0.insert(at, Item::Bookmarks);
        }
        out
    }

    pub fn to_json(&self) -> Value {
        json!({"items": self.0.iter().map(|i| i.id()).collect::<Vec<_>>(), "v": VERSION})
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

    /// Puts `item` at place `to` (a drag), the others keeping their order. False when it is not there or already
    /// stands there.
    pub fn move_to(&mut self, item: Item, to: usize) -> bool {
        let Some(at) = self.position(item) else {
            return false;
        };
        let to = to.min(self.0.len() - 1);
        if to == at {
            return false;
        }
        self.0.remove(at);
        self.0.insert(to, item);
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
/// The dock is in every window look (Max, 2026-12-17: all looks have the same sidebar).
/// Collapse sidebar is no tool: its button stands in the top row beside the navigation in every window look.
pub fn in_toolbar(item: Item, list: &DockList, pinned: bool) -> bool {
    let docked = list.has(item);
    match item {
        // Pinnable tools: the toolbar's pin counts (the dock holding the tool hides its button).
        Item::Downloads | Item::Terminal => pinned && !docked,
        // Tools only the dock and the toolbar show.
        Item::Settings | Item::History | Item::Bookmarks | Item::Shield | Item::Extensions => {
            !docked
        }
    }
}

// ---- The rainbow -------------------------------------------------------------------------------------------------

/// The rainbow's colour keys (Max, 2026-12-17: the first neon set "looks horrible"). Chosen in OKLCH, where equal steps of
/// lightness and chroma look equal: soft, slightly deep tones, never neon. Each key is (place 0..1, hue in degrees,
/// lightness, chroma). The hue is not an even step: an even step lands on a muddy olive between orange and green, so the
/// run goes coral, orange, golden yellow (a short step, lighter), fresh green, teal, blue, violet, and a gap of hue is
/// kept where the muddy colours are. Lightness is 0.60 to 0.82 and chroma 0.085 to 0.16, so every tile has the same
/// weight on the dark and on the light sidebars. The glyph is black on all of them (contrast over 7 on each).
const KEYS: [(f32, f32, f32, f32); 7] = [
    (0.0, 22.0, 0.66, 0.16),
    (0.18, 55.0, 0.74, 0.14),
    (0.30, 88.0, 0.82, 0.145),
    (0.44, 150.0, 0.70, 0.14),
    (0.60, 205.0, 0.70, 0.085),
    (0.80, 255.0, 0.64, 0.15),
    (1.0, 305.0, 0.60, 0.16),
];

/// The hue (OKLCH degrees) of the row's first tile, a coral red, and of its last, a violet.
#[cfg(test)]
pub const HUE_FIRST: f32 = KEYS[0].1;
#[cfg(test)]
pub const HUE_LAST: f32 = KEYS[KEYS.len() - 1].1;

/// The colour at place `t` (0 first tile, 1 last tile) as OKLCH: lightness, chroma, hue.
fn lch_at(t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let mut i = 0;
    while i + 2 < KEYS.len() && t > KEYS[i + 1].0 {
        i += 1;
    }
    let (a, b) = (KEYS[i], KEYS[i + 1]);
    let f = ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    (
        a.2 + (b.2 - a.2) * f,
        a.3 + (b.3 - a.3) * f,
        a.1 + (b.1 - a.1) * f,
    )
}

pub(crate) fn place(i: usize, n: usize) -> f32 {
    if n <= 1 {
        0.0
    } else {
        i as f32 / (n - 1) as f32
    }
}

/// The hue of tile `i` of `n`: the row always spans the whole rainbow. One tile is the first hue.
#[cfg(test)]
pub fn hue(i: usize, n: usize) -> f32 {
    lch_at(place(i, n)).2
}

/// Linear sRGB of an OKLCH colour (not clipped).
pub(crate) fn oklch_linear(l: f32, c: f32, h: f32) -> [f32; 3] {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_4 * s3,
        -0.004_196_086 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    ]
}

pub(crate) fn srgb8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let e = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The colours of `n` tiles, in order.
pub fn rainbow(n: usize) -> Vec<[u8; 3]> {
    (0..n)
        .map(|i| {
            let (l, c, h) = lch_at(place(i, n));
            oklch_linear(l, c, h).map(srgb8)
        })
        .collect()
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
            ring: slint::Color::default(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rainbow_spans_the_whole_row_for_every_count() {
        for n in 1..=MAX_TILES {
            let hues: Vec<f32> = (0..n).map(|i| hue(i, n)).collect();
            assert_eq!(hues[0], HUE_FIRST, "{n}");
            if n > 1 {
                assert!((hues[n - 1] - HUE_LAST).abs() < 1e-3, "{n}: {hues:?}");
                // The hue only goes on (no tile goes back) and every step is a real step.
                assert!(hues.windows(2).all(|w| w[1] - w[0] > 20.0), "{n}: {hues:?}");
            }
            assert_eq!(rainbow(n).len(), n);
        }
        // A tile's colour follows its place: the middle of three is the first of nothing else.
        assert_ne!(rainbow(3)[1], rainbow(7)[1]);
        assert_eq!(rainbow(3)[0], rainbow(7)[0]);
        assert_eq!(rainbow(3)[2], rainbow(7)[6]);
        // The ends: a red-leaning coral, and a violet (blue over green, red between).
        let (first, last) = (rainbow(7)[0], rainbow(7)[6]);
        assert!(first[0] > first[1] && first[0] > first[2], "{first:?}");
        assert!(last[2] > last[1] && last[0] > last[1], "{last:?}");
    }

    #[test]
    fn the_colours_are_soft_in_gamut_and_balanced_not_neon() {
        for k in KEYS {
            // Inside sRGB without clipping (a clipped colour would drift from the key).
            for v in oklch_linear(k.2, k.3, k.1) {
                assert!((-0.002..=1.002).contains(&v), "key {k:?}: {v}");
            }
            // Not neon: modest chroma and a lightness band.
            assert!(k.3 <= 0.17 && (0.58..=0.84).contains(&k.2), "{k:?}");
        }
        // No tile in any row is pure or saturated to the edge: no channel at both 0 and 255.
        for n in 1..=MAX_TILES {
            for c in rainbow(n) {
                let (lo, hi) = (*c.iter().min().unwrap(), *c.iter().max().unwrap());
                assert!(lo >= 40 && hi <= 245, "{n}: {c:?}");
            }
        }
        // The tiles weigh about the same: their relative luminance stays in one band.
        let lums: Vec<f64> = rainbow(7).into_iter().map(luminance).collect();
        let (lo, hi) = lums
            .iter()
            .fold((1.0f64, 0.0f64), |a, v| (a.0.min(*v), a.1.max(*v)));
        assert!(hi / lo < 2.6, "{lums:?}");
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
        // Between the keys too: a fine walk along the rainbow holds the contrast.
        for i in 0..=100 {
            let (l, c, h) = lch_at(i as f32 / 100.0);
            let rgb = oklch_linear(l, c, h).map(srgb8);
            assert!(contrast(rgb, ink_for(rgb)) >= 4.5, "place {i}: {rgb:?}");
        }
        assert!(contrast(PLUS_RGB, PLUS_INK) >= 4.5);
        assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-9);
        // One ink for the whole row, so the glyphs look alike: the dark one.
        assert!(rainbow(7).into_iter().all(|c| ink_for(c) == INK_DARK));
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
            DockList::from_json(
                &json!({"v": 2, "items": ["history", "bogus", 7, "history", "shield"]})
            )
            .items(),
            [Item::History, Item::Shield]
        );
        // Empty stays empty (only the "+" tile); none known is the default.
        assert!(
            DockList::from_json(&json!({"items": [], "v": 2}))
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
    fn a_dragged_tool_takes_its_new_place() {
        let mut l = DockList::new(&[
            Item::Settings,
            Item::History,
            Item::Downloads,
            Item::Shield,
            Item::Terminal,
            Item::Extensions,
        ]);
        assert!(l.move_to(Item::Settings, 2));
        assert_eq!(
            l.items()[..3],
            [Item::History, Item::Downloads, Item::Settings]
        );
        assert!(l.move_to(Item::Extensions, 0));
        assert_eq!(l.items()[0], Item::Extensions);
        assert!(!l.move_to(Item::Extensions, 0), "there already");
        assert!(l.move_to(Item::Extensions, 99));
        assert_eq!(l.items()[5], Item::Extensions, "held at the end");
        assert_eq!(l.items().len(), 6);
        l.remove(Item::History);
        assert!(!l.move_to(Item::History, 1));
    }

    #[test]
    fn a_saved_collapse_tile_becomes_extensions_in_its_place() {
        let read = |v: &[&str]| {
            DockList::from_json(&json!({ "items": v, "v": 2 }))
                .items()
                .to_vec()
        };
        assert_eq!(
            read(&["settings", "collapse", "history"]),
            [Item::Settings, Item::Extensions, Item::History]
        );
        // Once: a list that had both keeps one.
        assert_eq!(
            read(&["settings", "collapse", "extensions"]),
            [Item::Settings, Item::Extensions]
        );
        assert_eq!(read(&["collapse"]), [Item::Extensions]);
        assert!(Item::ALL.iter().all(|i| i.id() != "collapse"));
        assert_eq!(DockList::default().items()[6], Item::Extensions);
    }

    #[test]
    fn an_older_saved_dock_gets_bookmarks_once() {
        let read = |v: Value| DockList::from_json(&v).items().to_vec();
        assert_eq!(
            read(json!({"items": ["settings", "history", "shield"]})),
            [Item::Settings, Item::History, Item::Bookmarks, Item::Shield]
        );
        assert_eq!(
            read(json!({"items": ["shield"]})),
            [Item::Shield, Item::Bookmarks]
        );
        assert_eq!(read(json!({"items": []})), [Item::Bookmarks]);
        // Removed by the person: the saved list says so, and it stays out.
        let mut l = DockList::from_json(&json!({"items": ["history"]}));
        assert!(l.remove(Item::Bookmarks));
        assert_eq!(DockList::from_json(&l.to_json()), l);
        assert_eq!(DockList::default().items()[2], Item::Bookmarks);
        assert_eq!(Item::Bookmarks.name(), "Bookmarks");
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
        let mut l = DockList::new(&Item::DEFAULT[..6]);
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
        assert_eq!(l.items()[0], Item::Bookmarks);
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
        // Every tool: no "+" tile.
        assert_eq!(tiles(&DockList::default()).len(), 7);
        assert!(tiles(&DockList::default()).iter().all(|t| t.kind >= 0));
    }

    #[test]
    fn every_tool_is_in_exactly_one_place() {
        // A tool is in the dock or in the toolbar, never both and never neither.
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
                let bar = in_toolbar(i, l, true);
                assert!(docked ^ bar, "{i:?} in {l:?}: dock {docked}, toolbar {bar}");
            }
        }
        // By default the tools the dock holds today are not in the toolbar.
        let d = DockList::default();
        assert!(!in_toolbar(Item::Downloads, &d, true));
        assert!(!in_toolbar(Item::Terminal, &d, true));
        assert!(!in_toolbar(Item::Extensions, &d, true));
        // Removed from the dock, a tool is back in the toolbar.
        let mut l = DockList::default();
        l.remove(Item::Downloads);
        l.remove(Item::Settings);
        assert!(in_toolbar(Item::Downloads, &l, true));
        assert!(in_toolbar(Item::Settings, &l, true));
        // A pin that is off keeps a pinnable tool out of the toolbar.
        assert!(!in_toolbar(Item::Downloads, &l, false));
    }
}
