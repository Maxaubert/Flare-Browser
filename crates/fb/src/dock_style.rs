//! The dock's colour styles (Max, 2026-12-18: "add all these and let the user pick"): five per theme, chosen per
//! theme and kept in `settings.json` under [`KEY`]. Styles 1 to 4 are the theme's options -1 to -4 of the options
//! page (`research\flare-browser\2026-12-18-dock-colour-options.html`, values copied from its CSS), style 5 is the
//! rainbow of [`crate::foot_dock`] as it shipped ("Now", the default).
//!
//! A style is six stops, the page's six tiles. Like the rainbow, a row of `n` tiles spans them by place, so six tiles
//! get the page's colours exactly and a shorter row takes colours between the stops.

use fb_theme::look::Appearance;
use serde_json::{Map, Value, json};

use crate::foot_dock::{self, DockList};

/// The `settings.json` key, beside `foot_dock`: `{"dark": 2, "oled": 5, ...}` by the theme's word.
pub const KEY: &str = "foot_dock_style";

/// The styles of a theme, numbered 1 to `COUNT`.
pub const COUNT: u8 = 5;

/// The shipped colours, and the default.
pub const NOW: u8 = 5;

/// The page's six tiles.
const STOPS: usize = 6;

/// One theme's choice each, in `Appearance::ALL` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Styles([u8; Appearance::ALL.len()]);

impl Default for Styles {
    fn default() -> Self {
        Self([NOW; Appearance::ALL.len()])
    }
}

fn slot(a: Appearance) -> usize {
    usize::try_from(a.index()).unwrap_or(0)
}

impl Styles {
    pub fn get(&self, a: Appearance) -> u8 {
        self.0[slot(a)]
    }

    /// Sets the theme's style; false (nothing changes) for a number outside 1 to [`COUNT`] or the one it has.
    pub fn set(&mut self, a: Appearance, style: u8) -> bool {
        if !(1..=COUNT).contains(&style) || self.get(a) == style {
            return false;
        }
        self.0[slot(a)] = style;
        true
    }

    /// What the key's value holds; anything missing or not a whole number 1 to 5 is [`NOW`].
    pub fn from_json(v: &Value) -> Self {
        let mut out = Self::default();
        for a in Appearance::ALL {
            if let Some(n) = v[a.word()]
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=COUNT).contains(n))
            {
                out.0[slot(a)] = n;
            }
        }
        out
    }

    pub fn to_json(self) -> Value {
        Value::Object(
            Appearance::ALL
                .iter()
                .map(|a| (a.word().to_string(), json!(self.get(*a))))
                .collect::<Map<_, _>>(),
        )
    }
}

/// The names the options page gives the theme's styles 1 to 5.
pub fn names(a: Appearance) -> [&'static str; COUNT as usize] {
    match a {
        Appearance::Dark => ["Muted tint", "Deep jewel", "Outline", "Glyph only", "Now"],
        Appearance::Oled => ["Dim jewel", "Smoke tint", "Glyph only", "Hairline", "Now"],
        Appearance::Light => ["Pastel", "Soft solid", "Glyph only", "Outline", "Now"],
        Appearance::Cream => [
            "Paper inks",
            "Washed inks",
            "Ink glyphs",
            "Warm earth",
            "Now",
        ],
        Appearance::Noctua => [
            "Fan colours",
            "Brown to beige",
            "Tinted",
            "Glyph only",
            "Now",
        ],
    }
}

/// Red, green, blue, alpha.
pub type Rgba = [u8; 4];

const CLEAR: Rgba = [0, 0, 0, 0];

/// How one tile is painted: its fill, its 1.3 px inner ring (clear: none) and its glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub fill: Rgba,
    pub ring: Rgba,
    pub ink: Rgba,
}

/// The page's hues for Dark, OLED and Light (not the shipped rainbow's).
const HUES: [f32; STOPS] = [22.0, 55.0, 88.0, 150.0, 245.0, 305.0];
/// Cream-4's one warm family.
const EARTH: [f32; STOPS] = [30.0, 48.0, 66.0, 82.0, 98.0, 115.0];

/// An `oklch(L C h / a)` of the page, without the hue.
type Lca = (f32, f32, f32);

const PRINT: [u32; STOPS] = [0xb4482f, 0xcc6d1c, 0xa8801a, 0x647c33, 0x3f6f82, 0x8a5378];
const FAN: [u32; STOPS] = [0xb5654a, 0xc98d5c, 0xd9b77e, 0x9c9a68, 0x8a7f72, 0xa9756a];
const BROWNS: [u32; STOPS] = [0x6e3b30, 0x83503b, 0x9a6a49, 0xb2875d, 0xc8a679, 0xdcc59c];
const BROWN_INKS: [u32; STOPS] = [0xf0e2c6, 0xf6ead0, 0xfdf3da, 0x2a1a0c, 0x2a1a0c, 0x2a1a0c];
const WARM: [u32; STOPS] = [0xe08a6c, 0xe2a66e, 0xe2c489, 0xbcba82, 0xc3b5a1, 0xd79c8d];

/// `color-mix(in srgb, X 17%, transparent)`: X at 17 % alpha.
const WASH: f32 = 0.17;

/// A style's recipe.
enum Recipe {
    /// Every part of a tile in the stop's hue.
    Hued {
        hues: [f32; STOPS],
        fill: Option<Lca>,
        ring: Option<Lca>,
        ink: (f32, f32),
    },
    /// The stops' own colours: the fill (at this alpha, 0: none) and the glyph.
    Inks {
        fill: [u32; STOPS],
        alpha: f32,
        ink: [u32; STOPS],
    },
}

/// Styles 1 to 4 of a theme (`None`: style 5, or no such style).
fn recipe(a: Appearance, style: u8) -> Option<Recipe> {
    let hued = |hues, fill, ring, ink| {
        Some(Recipe::Hued {
            hues,
            fill,
            ring,
            ink,
        })
    };
    let inks = |fill, alpha, ink| Some(Recipe::Inks { fill, alpha, ink });
    match (a, style) {
        (Appearance::Dark, 1) => hued(HUES, Some((0.62, 0.12, 0.2)), None, (0.8, 0.1)),
        (Appearance::Dark, 2) => hued(HUES, Some((0.42, 0.085, 1.0)), None, (0.93, 0.035)),
        (Appearance::Dark, 3) => hued(HUES, None, Some((0.74, 0.1, 0.45)), (0.74, 0.1)),
        (Appearance::Dark, 4) => hued(HUES, None, None, (0.74, 0.1)),
        (Appearance::Oled, 1) => hued(HUES, Some((0.29, 0.065, 1.0)), None, (0.76, 0.09)),
        (Appearance::Oled, 2) => hued(HUES, Some((0.55, 0.11, 0.15)), None, (0.7, 0.09)),
        (Appearance::Oled, 3) => hued(HUES, None, None, (0.66, 0.1)),
        (Appearance::Oled, 4) => hued(HUES, None, Some((0.65, 0.09, 0.33)), (0.65, 0.09)),
        (Appearance::Light, 1) => hued(HUES, Some((0.92, 0.045, 1.0)), None, (0.46, 0.12)),
        (Appearance::Light, 2) => hued(HUES, Some((0.83, 0.085, 1.0)), None, (0.27, 0.07)),
        (Appearance::Light, 3) => hued(HUES, None, None, (0.53, 0.13)),
        (Appearance::Light, 4) => hued(
            HUES,
            Some((0.52, 0.12, 0.06)),
            Some((0.52, 0.12, 0.35)),
            (0.52, 0.12),
        ),
        (Appearance::Cream, 1) => inks(PRINT, 1.0, [0xfff6dc; STOPS]),
        (Appearance::Cream, 2) => inks(PRINT, WASH, PRINT),
        (Appearance::Cream, 3) => inks(PRINT, 0.0, PRINT),
        (Appearance::Cream, 4) => hued(EARTH, Some((0.82, 0.075, 1.0)), None, (0.3, 0.06)),
        (Appearance::Noctua, 1) => inks(FAN, 1.0, [0x2a1a0c; STOPS]),
        (Appearance::Noctua, 2) => inks(BROWNS, 1.0, BROWN_INKS),
        (Appearance::Noctua, 3) => inks(WARM, WASH, WARM),
        (Appearance::Noctua, 4) => inks(WARM, 0.0, WARM),
        _ => None,
    }
}

fn alpha(a: f32) -> u8 {
    (a * 255.0).round().clamp(0.0, 255.0) as u8
}

fn oklch(l: f32, c: f32, h: f32, a: f32) -> Rgba {
    let [r, g, b] = foot_dock::oklch_linear(l, c, h).map(foot_dock::srgb8);
    [r, g, b, alpha(a)]
}

fn rgb(x: u32) -> [u8; 3] {
    let [_, r, g, b] = x.to_be_bytes();
    [r, g, b]
}

fn mix(a: [u8; 3], b: [u8; 3], f: f32) -> [u8; 3] {
    std::array::from_fn(|k| {
        (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f).round() as u8
    })
}

/// The face at place `t` (0 first tile, 1 last) of a recipe.
fn face_at(r: &Recipe, t: f32) -> Face {
    let pos = t.clamp(0.0, 1.0) * (STOPS - 1) as f32;
    let i = (pos.floor() as usize).min(STOPS - 2);
    let f = pos - i as f32;
    match r {
        Recipe::Hued {
            hues,
            fill,
            ring,
            ink,
        } => {
            let h = hues[i] + (hues[i + 1] - hues[i]) * f;
            let paint = |p: &Option<Lca>| p.map_or(CLEAR, |(l, c, a)| oklch(l, c, h, a));
            Face {
                fill: paint(fill),
                ring: paint(ring),
                ink: oklch(ink.0, ink.1, h, 1.0),
            }
        }
        Recipe::Inks {
            fill,
            alpha: a,
            ink,
        } => {
            let [r, g, b] = mix(rgb(fill[i]), rgb(fill[i + 1]), f);
            let fill = if *a > 0.0 {
                [r, g, b, alpha(*a)]
            } else {
                CLEAR
            };
            let (one, two) = (rgb(ink[i]), rgb(ink[i + 1]));
            // A light ink beside a dark one (Brown to beige) is never mixed to a grey: the better reading of the two.
            let apart = foot_dock::contrast(one, two) > 3.0;
            let [ir, ig, ib] = if apart && f > 0.001 && f < 0.999 {
                if foot_dock::contrast([r, g, b], one) >= foot_dock::contrast([r, g, b], two) {
                    one
                } else {
                    two
                }
            } else {
                mix(one, two, f)
            };
            Face {
                fill,
                ring: CLEAR,
                ink: [ir, ig, ib, 255],
            }
        }
    }
}

/// The faces of `n` tiles in a theme's style 1 to 4 (empty for style 5, which is [`foot_dock::tiles`]).
pub fn faces(a: Appearance, style: u8, n: usize) -> Vec<Face> {
    let Some(r) = recipe(a, style) else {
        return Vec::new();
    };
    (0..n)
        .map(|i| face_at(&r, foot_dock::place(i, n)))
        .collect()
}

/// The "+" tile beside styles 1 to 4: no hue, a quiet ring and glyph in the theme's icon grey (the page shows none).
pub fn plus_face(a: Appearance) -> Face {
    let [r, g, b, _] = a.resolve().palette.icon;
    Face {
        fill: CLEAR,
        ring: [r, g, b, alpha(0.45)],
        ink: [r, g, b, 255],
    }
}

fn colour([r, g, b, a]: Rgba) -> slint::Color {
    slint::Color::from_argb_u8(a, r, g, b)
}

/// The tiles as the window takes them, in the theme's chosen style.
pub fn slint_tiles(list: &DockList, a: Appearance, style: u8) -> Vec<crate::DockTile> {
    let mut out = foot_dock::slint_tiles(list);
    if recipe(a, style).is_none() {
        return out;
    }
    let faces = faces(a, style, list.items().len());
    for (i, t) in out.iter_mut().enumerate() {
        // Past the items stands only the "+" tile.
        let f = faces.get(i).copied().unwrap_or_else(|| plus_face(a));
        t.colour = colour(f.fill);
        t.ink = colour(f.ink);
        t.ring = colour(f.ring);
    }
    out
}

/// The picker's five previews of a theme: the name and the default six tiles.
pub fn swatches(a: Appearance) -> Vec<crate::DockStyleSwatch> {
    let list = DockList::default();
    (1..=COUNT)
        .zip(names(a))
        .map(|(style, name)| crate::DockStyleSwatch {
            name: name.into(),
            tiles: slint::ModelRc::new(slint::VecModel::from(slint_tiles(&list, a, style))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foot_dock::Item;
    use slint::Model;

    #[test]
    fn every_theme_has_five_complete_styles_for_every_row_length() {
        for a in Appearance::ALL {
            assert!(names(a).iter().all(|n| !n.is_empty()), "{a:?}");
            assert_eq!(names(a)[4], "Now");
            for style in 1..NOW {
                for n in 0..=Item::ALL.len() {
                    let f = faces(a, style, n);
                    assert_eq!(f.len(), n, "{a:?}-{style}");
                    for t in f {
                        assert_eq!(t.ink[3], 255, "{a:?}-{style}: {t:?}");
                        // On a filled tile the glyph stands apart from the fill.
                        if t.fill[3] == 255 {
                            let c = |v: Rgba| [v[0], v[1], v[2]];
                            let k = foot_dock::contrast(c(t.fill), c(t.ink));
                            assert!(k >= 2.5, "{a:?}-{style} {n}: {t:?} {k:.2}");
                        }
                    }
                }
            }
            assert!(recipe(a, NOW).is_none() && recipe(a, 0).is_none() && recipe(a, 6).is_none());
        }
    }

    #[test]
    fn style_five_is_the_shipped_row_in_every_theme() {
        for a in Appearance::ALL {
            for n in 0..=Item::ALL.len() {
                let list = DockList::new(&Item::ALL[..n]);
                assert_eq!(slint_tiles(&list, a, NOW), foot_dock::slint_tiles(&list));
            }
        }
    }

    #[test]
    fn six_tiles_take_the_pages_colours() {
        let six = |a, s| faces(a, s, 6);
        let solid = |x: u32| {
            let [r, g, b] = rgb(x);
            [r, g, b, 255]
        };
        let c1 = six(Appearance::Cream, 1);
        assert_eq!((c1[0].fill, c1[0].ink), (solid(0xb4482f), solid(0xfff6dc)));
        assert_eq!(c1[5].fill, solid(0x8a5378));
        let c2 = six(Appearance::Cream, 2);
        assert_eq!(c2[1].fill, [0xcc, 0x6d, 0x1c, 43]);
        assert_eq!(c2[1].ink, solid(0xcc6d1c));
        let n2 = six(Appearance::Noctua, 2);
        assert_eq!((n2[1].fill, n2[1].ink), (solid(0x83503b), solid(0xf6ead0)));
        assert_eq!((n2[3].fill, n2[3].ink), (solid(0xb2875d), solid(0x2a1a0c)));
        let d3 = six(Appearance::Dark, 3);
        assert_eq!(d3[4].fill, CLEAR);
        assert_eq!(d3[4].ring, oklch(0.74, 0.1, 245.0, 0.45));
        assert_eq!(d3[4].ink, oklch(0.74, 0.1, 245.0, 1.0));
        let c4 = six(Appearance::Cream, 4);
        assert_eq!(c4[5].fill, oklch(0.82, 0.075, 115.0, 1.0));
        // Glyph only styles paint nothing but the glyph.
        for (a, s) in [
            (Appearance::Dark, 4),
            (Appearance::Oled, 3),
            (Appearance::Light, 3),
            (Appearance::Cream, 3),
            (Appearance::Noctua, 4),
        ] {
            assert!(six(a, s).iter().all(|f| f.fill == CLEAR && f.ring == CLEAR));
        }
    }

    #[test]
    fn a_plus_tile_takes_the_quiet_face() {
        let list = DockList::new(&[Item::Settings]);
        let t = slint_tiles(&list, Appearance::Light, 1);
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].kind, -1);
        assert_eq!(t[1].ink, colour(plus_face(Appearance::Light).ink));
        let all = swatches(Appearance::Noctua);
        assert_eq!(all.len(), 5);
        assert!(all.iter().all(|s| s.tiles.row_count() == 6));
    }

    #[test]
    fn each_theme_keeps_its_own_choice_and_bad_values_are_now() {
        assert_eq!(Styles::from_json(&Value::Null), Styles::default());
        assert_eq!(Styles::from_json(&json!("2")), Styles::default());
        let s = Styles::from_json(
            &json!({"dark": 2, "oled": 0, "light": 9, "cream": "3", "noctua": 1.5}),
        );
        assert_eq!(s.get(Appearance::Dark), 2);
        for a in [
            Appearance::Oled,
            Appearance::Light,
            Appearance::Cream,
            Appearance::Noctua,
        ] {
            assert_eq!(s.get(a), NOW, "{a:?}");
        }
        let mut s = Styles::default();
        assert!(s.set(Appearance::Cream, 4));
        assert!(!s.set(Appearance::Cream, 4) && !s.set(Appearance::Cream, 6));
        assert!(s.set(Appearance::Oled, 1));
        assert_eq!(Styles::from_json(&s.to_json()), s);
        // Through the profile: an old file without the key keeps working, and the other keys stay.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        std::fs::write(
            &file,
            r#"{"foot_dock":{"items":["history"]},"appearance":"cream"}"#,
        )
        .unwrap();
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.dock_styles, Styles::default());
        crate::settings_file::update(&file, KEY, s.to_json()).unwrap();
        foot_dock::save(&file, &DockList::default()).unwrap();
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.dock_styles, s);
        assert_eq!(t.dock_styles.get(t.appearance), 4);
    }
}
